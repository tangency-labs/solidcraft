"""Small independent Vulkan readback of the actual SolidCraft v2 WGSL kernels."""
import argparse,gzip,json,struct
from pathlib import Path
import numpy as np
import wgpu

def render(source, color, blocker=False, depth=2,fixture=None,samples=1,seed=1948,sobol=False):
    device=wgpu.gpu.request_adapter_sync().request_device_sync()
    module=device.create_shader_module(code=source)
    width,height=fixture[0]['resolution'] if fixture else (8,8)
    count=width*height
    groups=(count+63)//64
    U=wgpu.BufferUsage
    make=lambda raw,usage:device.create_buffer_with_data(data=raw,usage=usage)
    empty=lambda size,usage:device.create_buffer(size=size,usage=usage)
    f32=lambda a:struct.pack('<'+'f'*len(a),*a)
    u32=lambda a:struct.pack('<'+'I'*len(a),*a)
    camera=[0,0,2,0,.1,0,0,0,0,.1,0,0,0,0,1,0,0,.6,.8,0,1.4,1.4,1.4,0,.08,.08,.08,0]
    def quad(out,x0,y0,x1,y1,z,color):
        corners=[(x0,y0,z,0),(x1,y0,z,0),(x1,y1,z,0),(x0,y1,z,0)]
        for a,b,c in [(0,1,2),(0,2,3)]:out.extend((*corners[a],*corners[b],*corners[c],*color))
    tris=[]
    if fixture:
        manifest,meshes=fixture
        assert manifest['case']=='emissive_edge' and manifest['camera']['type']=='ORTHO'
        world=np.asarray(manifest['camera']['world']);half=manifest['camera']['ortho_span']/2
        camera=[*world[:3,3],0,*(world[:3,0]*half),float(sobol),*(world[:3,1]*half*height/width),0,*world[:3,2],0,
                0,.6,.8,0,0,0,0,0,0,0,0,1]
        for obj in meshes:
            for t,slot in zip(obj['triangles'],obj['triangle_material_slots'],strict=True):
                m=manifest['materials'][obj['material_slots'][slot]]
                assert m['emission']>0
                for corner in t: tris.extend([*obj['vertices'][corner],0])
                tris.extend([*m['linear_rgb'],m['emission']])
    else:
        quad(tris,-4,-4,4,4,0,color)
        if blocker:quad(tris,-1,.45,1,1.05,1,(0,0,0,0))
    n=len(tris)//16
    params=make(f32(camera)+u32([width,height,seed,0]),U.UNIFORM|U.COPY_DST)
    tri=make(f32(tris),U.STORAGE)
    coords=np.array(tris).reshape(n,4,4)[:,:3,:3].reshape(-1,3)
    node=lambda lo,start,hi,num:struct.pack('<3fI3fI',*lo,start,*hi,num)
    if blocker:
        assert n==4
        low,high=coords[:6],coords[6:]
        bvh=(node(coords.min(0),1,coords.max(0),0)+node(low.min(0),0,low.max(0),2)
             +node(high.min(0),2,high.max(0),2))
    else:
        bvh=node(coords.min(0),0,coords.max(0),n)
    nodes=make(bvh,U.STORAGE)
    paths=empty(count*112,U.STORAGE)
    both=[empty(4+count*4,U.STORAGE|U.COPY_DST) for _ in range(2)]
    film=empty(count*16,U.STORAGE|U.COPY_SRC)
    layout=device.create_bind_group_layout(entries=[{'binding':i,'visibility':wgpu.ShaderStage.COMPUTE,
        'buffer':{'type':'uniform' if i==0 else 'read-only-storage' if i<=2 else 'storage'}} for i in range(7)])
    pipe_layout=device.create_pipeline_layout(bind_group_layouts=[layout])
    pipes={n:device.create_compute_pipeline(layout=pipe_layout,compute={'module':module,'entry_point':n})
           for n in ('primary','intersect','shade','shadow','accumulate')}
    binds=[device.create_bind_group(layout=layout,entries=[{'binding':i,'resource':{'buffer':b}}
               for i,b in enumerate((params,tri,nodes,paths,both[a],both[1-a],film))]) for a in range(2)]
    for ordinal in range(samples):
        device.queue.write_buffer(params,124,u32([ordinal]))
        encoder=device.create_command_encoder()
        def dispatch(entry,a):
            p=encoder.begin_compute_pass()
            p.set_bind_group(0,binds[a]);p.set_pipeline(pipes[entry]);p.dispatch_workgroups(groups);p.end()
        dispatch('primary',0)
        for i in range(depth):
            a=i%2;encoder.clear_buffer(both[1-a],0,4)
            for stage in ('intersect','shade','shadow'):dispatch(stage,a)
        dispatch('accumulate',0)
        device.queue.submit([encoder.finish()])
    raw=device.queue.read_buffer(film)
    return np.frombuffer(raw,dtype='<f4').reshape((height,width,4))/samples

def main():
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('shader',type=Path)
    parser.add_argument('--fixture',type=Path);parser.add_argument('--output',type=Path);parser.add_argument('--samples',type=int,default=16);parser.add_argument('--sobol',action='store_true')
    args=parser.parse_args()
    source=args.shader.read_text()
    emission=render(source,(.25,.5,.75,2))
    np.testing.assert_array_equal(emission,np.broadcast_to([.5,1,1.5,1],(8,8,4)))
    albedo=np.array([.25,.5,.75]); directe=render(source,(*albedo,0),depth=1)
    np.testing.assert_allclose(directe[:,:,:3],np.broadcast_to(albedo*1.4*.8/np.pi,(8,8,3)),atol=2e-7)
    shadow=render(source,(*albedo,0),blocker=True,depth=1)
    np.testing.assert_array_equal(shadow[:,:,:3],np.zeros((8,8,3)))
    bounce=render(source,(*albedo,0))
    np.testing.assert_allclose(bounce[:,:,:3],directe[:,:,:3]+albedo*.08,atol=2e-7)
    print('PASS: all five Vulkan stages; 64 emissive pixels, diffuse energy, hard shadow, second-bounce environment.')
    if args.fixture:
        import OpenEXR
        m=json.loads(args.fixture.read_text())
        meshes=json.loads(gzip.decompress((args.fixture.parent/m['meshes']).read_bytes()))
        image=render(source,None,fixture=(m,meshes),samples=args.samples,seed=37,depth=1,sobol=args.sobol)
        assert np.isfinite(image).all() and (image>=0).all() and image[:,:,3].max()==1
        args.output.parent.mkdir(parents=True,exist_ok=True)
        with OpenEXR.File({}, {c:image[:,:,i].copy() for i,c in enumerate('RGBA')}) as out:out.write(str(args.output))
        print(f'PASS: full lab fixture {m["case"]}; {image.shape[1]}×{image.shape[0]} at {args.samples} spp.')
if __name__=='__main__':main()
