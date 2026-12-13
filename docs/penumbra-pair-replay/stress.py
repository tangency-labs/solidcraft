from oracle import *
rng=random.Random(21027)
stats={}
for kind in ['separated','bonded','oneulp','edge','grazing','transverse','limit','vertex','microgap','overlap']:
 c=collections.Counter()
 for i in range(256):
  a=2.**rng.randrange(-12,13); z=F((rng.random()+1)*a)
  h=(.25*a,.25*a,0);d=(0,0,1);l=(0,0,0)
  t=tri(0,0,z,a,0);z2=F(z+.03*a);sl=0
  if kind=='bonded':z2=z
  if kind=='oneulp':z2=V(B(z)+(1 if i%2 else -1))
  if kind=='edge':h=(a*.5,a*.5,0);l=((i%3-1)*a*2**-33,0,0)
  if kind=='vertex':h=(0,0,0)
  if kind=='grazing': d=(1,0,2**(-12-i%16));h=(-z/d[2]+a*.25,a*.25,0)
  if kind=='transverse':sl=.25*a;z2=z; l=((i%3-1)*a*2**-24,0,0)
  if kind=='limit':z2=2**18
  if kind=='microgap':z2=F(z+2**-20*a)
  if kind=='overlap':z2=F(z-2**-20*a)
  t2=tri(0,0,z2,a,sl)
  q=tuple(tuple(map(vec,v)) for v in (t,t2))+(vec(h),vec(l),vec(d))
  exact=independent(q)
  for v,k in [(q,exact),((q[1],q[0],*q[2:]),[0,2,1,3][exact])]:
   assert independent(v)==k
   for ftz in (False,True):
    o=portable_order(v,interval(ftz));assert o==4 or o==k,(o,k,v)
    c['fallback' if o==4 else 'certified']+=1
 stats[kind]=c
print(json.dumps(stats))
for n in [0,1,2,63,64,65,127,128,129,32768]:
 for cap in [0,1,63,64,n]:
  for prob in [0,0.001,.05,.5,1.0]:
   rays=list(range(n));rng.shuffle(rays)
   M=[i for i in rays if rng.random()<prob];S=set(M)
   slots=list(M);rng.shuffle(slots);groups=0
   for j in range(len(slots)):
    if j>=cap:groups=max(groups,(n+63)//64)
    elif j%64==0:groups=max(groups,j//64+1)
   ids=rays if len(M)>cap else slots
   got=[i for i in ids[:groups*64] if i in S]
   assert len(got)==len(M) and set(got)==S
print("250 queue cases OK")
