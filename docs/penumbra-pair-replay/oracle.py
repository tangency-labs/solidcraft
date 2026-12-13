import struct,random,json,time,collections,math
F=lambda x:struct.unpack('<f',struct.pack('<f',x))[0]
B=lambda x:struct.unpack('<I',struct.pack('<f',x))[0]
V=lambda x:struct.unpack('<f',struct.pack('<I',x))[0]
M=V(0x00800000)
def ix(x):
 b=B(x);m=b&0x7fffffff
 return (0,M) if 0<m<0x00800000 and not b>>31 else (-M,0) if 0<m<0x00800000 else (x,x)
def expand(l,h,ftz):
 try:a,b=B(l),B(h)
 except OverflowError:return None
 am,bm=a&0x7fffffff,b&0x7fffffff
 if max(am,bm)>=0x7f7ffffe:return None
 return V(a+(2 if a>>31 else -2)) if am>0x00800002 else -M,V(b+(-2 if b>>31 else 2)) if bm>0x00800002 else M
def rnd(x,ftz):
 try:y=F(x)
 except OverflowError:return float('inf') if x>0 else -float('inf')
 return 0. if ftz and abs(y)<M else y
def interval(ftz):
 def add(a,b):
  if a is None or b is None:return None
  if a==(0,0):return b
  if b==(0,0):return a
  return expand(rnd(a[0]+b[0],ftz),rnd(a[1]+b[1],ftz),ftz)
 def neg(a):return (-a[1],-a[0]) if a is not None else None
 def mul(a,b):
  if a is None or b is None:return None
  if a==(0,0) or b==(0,0):return (0,0)
  p=[rnd(x*y,ftz) for x in a for y in b];return expand(min(p),max(p),ftz)
 return ix,add,neg,mul
def order(q,ops,exact=False):
 conv,add,neg,mul=ops
 sub=lambda a,b:add(a,neg(b))
 av=lambda a,b:tuple(add(i,j) for i,j in zip(a,b))
 sv=lambda a,b:tuple(sub(i,j) for i,j in zip(a,b))
 dot=lambda a,b:add(add(mul(a[0],b[0]),mul(a[1],b[1])),mul(a[2],b[2]))
 cross=lambda a,b:tuple(sub(mul(a[i],b[j]),mul(a[j],b[i])) for i,j in ((1,2),(2,0),(0,1)))
 cv=lambda a:tuple(map(conv,a))
 ta,tb,h,l,d=q;o=av(cv(h),cv(l));d=cv(d)
 def hit(t):
  a,b,c=map(cv,t);e,f,s=sv(b,a),sv(c,a),sv(o,a);p,v=cross(d,f),cross(s,e)
  den,num,u,w=dot(e,p),dot(f,v),dot(s,p),dot(d,v)
  if None in (den,num,u,w):return 4,None,None
  if den==(0,0):return 0,None,None
  if den[1]<0:den,num,u,w=map(neg,(den,num,u,w))
  if den[0]<=0:return 4,None,None
  r=sub(den,add(u,w))
  if r is None:return 4,None,None
  if min(i[1] for i in (r,num,u,w))<0:return 0,None,None
  return (1 if min(i[0] for i in (r,num,u,w))>=0 else 4),num,den
 x,a,b=hit(ta);y,c,d=hit(tb)
 if 4 in (x,y):return 4
 if x*y==0:return x+2*y
 z=sub(mul(a,d),mul(c,b))
 return 4 if z is None else 1 if z[1]<0 else 2 if z[0]>0 else 3 if exact else 4
def asint(x):
 raw=B(x);e=(raw>>23)&255;m=raw&0x7fffff
 i=m if e==0 else (m|0x800000)<<(e-1)
 return -i if raw>>31 else i
EX=(lambda x:(asint(x),)*2,lambda a,b:(a[0]+b[0],)*2,lambda a:(-a[0],)*2,lambda a,b:(a[0]*b[0],)*2)
def independent(q):
 ta,tb,hi,lo,dd=q
 vec=lambda v:tuple(map(asint,v))
 sub=lambda a,b:tuple(x-y for x,y in zip(a,b))
 dot=lambda a,b:sum(x*y for x,y in zip(a,b))
 cross=lambda a,b:tuple(a[i]*b[j]-a[j]*b[i] for i,j in ((1,2),(2,0),(0,1)))
 o=tuple(x+y for x,y in zip(vec(hi),vec(lo)));d=vec(dd)
 def hit(t):
  a,b,c=map(vec,t);n=cross(sub(b,a),sub(c,a))
  den=dot(n,d);num=dot(n,sub(a,o))
  if not den:return None
  if den<0:den=-den;num=-num
  if num<0:return None
  p=tuple(x*den+y*num for x,y in zip(o,d))
  for u,v in ((a,b),(b,c),(c,a)):
   w=tuple(x-y*den for x,y in zip(p,u))
   if dot(n,cross(sub(v,u),w))<0:return None
  return num,den
 a,b=hit(ta),hit(tb)
 if a is None or b is None:return int(a is not None)+2*int(b is not None)
 s=a[0]*b[1]-b[0]*a[1]
 return 1 if s<0 else 2 if s>0 else 3
def tri(x,y,z,s,sl):
 return ((x,y,z),(x+s,y,z+sl),(x,y+s,z-sl))
def vec(v):return tuple(map(F,v))
def test():
 rng=random.Random(92643);qstats={};t=time.monotonic();native=[]
 for kind in ('ordinary','one_ulp','contact','edge','miss','mixed_scale','subnormal','near_parallel','cancel_origin'):
  cnt=collections.Counter()
  for i in range(512):
   s=2.**rng.randrange(-5,5);x=rng.randrange(-7,8)*s;y=rng.randrange(-7,8)*s
   z=(1+rng.random())*s;z2=z+.1*s
   slope=s*rng.choice([0,.125,-.125]);sl2=slope
   h=(x+.2*s,y+.2*s,0);l=(0.,0.,0.);d=(0.,0.,1.)
   ax,ay=x,y
   if kind=='one_ulp':z2=V(B(F(z))+rng.choice([-2,-1,0,1,2]))
   if kind=='contact':z2=z
   if kind=='edge':h=(x+s/2,y+s/2,0);l=(rng.choice([-1,0,1])*2.**-23*s,0.,0.)
   if kind=='miss':ax+=rng.choice([0,2])*s;h=(x+.2*s,y+rng.choice([.2,2])*s,0)
   if kind in ('mixed_scale','subnormal'):
    s=2.**rng.randrange(-143,126 if kind=='mixed_scale' else -126);x=y=ax=ay=0;z=s;z2=2*s;slope=sl2=0;h=(s/8,s/4,0)
   if kind=='near_parallel':
    d=(1,0,2.**rng.randrange(-125,-23));h=(x+.2*s,y+.2*s,z-s*2.**-30)
   if kind=='cancel_origin':
    h=(x+.2*s,y+.2*s,2.**rng.randrange(8,100));l=(0.,0.,-h[2]);z2=z+.001*s
   q=(tuple(map(vec,tri(x,y,z,s,slope))),tuple(map(vec,tri(ax,ay,z2,s,sl2))),vec(h),vec(l),vec(d))
   a=order(q,EX,True);assert a!=4 and a==independent(q),(kind,q,a,independent(q))
   cnt['exact_'+str(a)]+=1
   for mode,ops in modes.items():
    got=scale_order(q,ops,mode=="scale_split_ftz") if mode.startswith("scale_") else portable_order(q,ops) if mode.startswith("portable_") else order(q,ops)
    if got!=4:assert got==a,(kind,mode,q,a,got)
    cnt[mode+('_replay' if got==4 else '_certified')]+=1
   native.append((q,a))
  qstats[kind]=dict(cnt)
 with open('queries.bin','wb') as f,open('expected.bin','wb') as e:
  for (a,b,h,l,d),want in native:
   for v in [*a,*b,h,l,d]:f.write(struct.pack('<IIII',*map(B,v),0))
   e.write(struct.pack('<I',want))
 print(json.dumps(dict(cases=qstats,seconds=round(time.monotonic()-t,3)),indent=2))
def double():
 def outward(l,h):
  return (math.nextafter(l,-math.inf),math.nextafter(h,math.inf))
 def add(a,b):
  if a==(0,0):return b
  if b==(0,0):return a
  return outward(a[0]+b[0],a[1]+b[1])
 def mul(a,b):
  if a==(0,0) or b==(0,0):return (0,0)
  p=[x*y for x in a for y in b];return outward(min(p),max(p))
 return (lambda x:(x,x),add,lambda a:(-a[1],-a[0]),mul)
def portable_order(q, ops):
 # Conservative overflow contract: maxima form a single raw finite gate,
 # before any floating-point arithmetic. Keep exact replay for all others.
 bound=0x48000000 # 2**17
 vtx=[v for t in q[:2] for v in t]
 if any(B(x)&0x7fffffff>bound for v in vtx+list(q[2:]) for x in v):
  return 4
 return order(q,ops)
def scale_order(q,ops,split=False):
 vectors=[v for t in q[:2] for v in t]+list(q[2:-1] if split else q[2:])
 peak=max(map(abs,(x for v in vectors for x in v)))
 shift=-math.frexp(peak)[1] if peak else 0
 def vec(v,ds=False):
  out=[]
  dp=max(map(abs,v)) if ds else 0
  sc=(-math.frexp(dp)[1] if dp else 0) if ds else shift
  for x in v:
   y=math.ldexp(x,sc); z=F(y)
   # Do not silently drop input bits, and require normal intermediates
   # for input reconstruction under FTZ.
   if z!=y or (z!=0 and abs(z)<M): raise ValueError()
   out.append(z)
  return tuple(out)
 try: a,b,h,l,d=q; r=(tuple(map(vec,a)),tuple(map(vec,b)),vec(h),vec(l),vec(d,split))
 except ValueError: return 4
 # Common exact scale multiplies every triple product by s^3 and
 # comparison cross-products by s^6 (both positive). With split positive D scale, t rescales monotonically; hit order is unchanged.
 return portable_order(r,ops)
modes={'round_to_nearest':interval(False),'ftz':interval(True),'float64_spike':double(),'portable_rn':interval(False),'portable_ftz':interval(True),'scale_ftz':interval(True),'scale_split_ftz':interval(True)}
if __name__=='__main__':test()
