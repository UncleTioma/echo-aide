# Draws the pictures of the README from made-up data, without opening a window (needs Pillow and numpy):
#   python scripts/readme_images.py target/release/echo-aide.exe docs/images
import subprocess,sys,os,tempfile
from PIL import Image,ImageDraw,ImageFilter,ImageChops
import numpy as np
exe,out=os.path.abspath(sys.argv[1]),sys.argv[2]; os.makedirs(out,exist_ok=True)
tmp=tempfile.mkdtemp(); env=dict(os.environ,ECHO_TEST='1',ECHO_HOME=tmp)
S=2
def shot(view,*o,scale=S):
    p=os.path.join(tmp,view+'-'.join(o).replace('=','')+'.png')
    subprocess.run([exe,'--render',view,p,f'scale={scale}',*o],env=env,check=True,timeout=60,capture_output=True)
    return Image.open(p).convert('RGBA')
def wall(w,h,light=False):
    y,x=np.mgrid[0:h:4,0:w:4].astype(float); x/=w; y/=h
    base=np.array([226,230,244] if light else [16,17,34],float); im=np.ones((*x.shape,3))*base
    for cx,cy,r,c,a in ((.18,.2,.5,(92,84,235),.75),(.85,.15,.45,(38,120,220),.6),(.6,.95,.55,(150,70,200),.55),(.05,.95,.4,(30,150,160),.4)):
        g=(a*np.exp(-(((x-cx)*1.5)**2+(y-cy)**2)/(r*r*.5)))[...,None]*(.45 if light else .8); im=im*(1-g)+np.array(c)*g
    return Image.fromarray(im.clip(0,255).astype('uint8')).resize((w,h),Image.BICUBIC).convert('RGBA')
def rounded(im,r,inset=0):
    w,h=im.size
    m=Image.new('L',(w*2,h*2),0); i=inset*2
    ImageDraw.Draw(m).rounded_rectangle((i,i,w*2-i-1,h*2-i-1),r*2,fill=255); m=m.resize((w,h),Image.LANCZOS)
    im=im.copy(); im.putalpha(ImageChops.multiply(im.getchannel('A'),m)); return im
def put(bg,im,x,y,blur=36,a=130):
    x,y=int(x),int(y); s=Image.new('RGBA',bg.size,(0,0,0,0)); k=Image.new('RGBA',im.size,(0,0,0,0)); k.putalpha(im.getchannel('A').point(lambda v:v*a//255))
    s.paste(k,(x,y+16)); bg.alpha_composite(s.filter(ImageFilter.GaussianBlur(blur))); bg.alpha_composite(im,(x,y))
def save(im,n):
    if im.width>2400: im=im.resize((2400,im.height*2400//im.width),Image.LANCZOS)
    im.convert('RGB').save(os.path.join(out,n+'.png'),optimize=True); print(n,im.size,os.path.getsize(os.path.join(out,n+'.png'))//1024,'KB')
bar=shot('bar'); W=bar.width; H=int(W*.56)
bg=wall(W,H); by=H-bar.height
bg.alpha_composite(bar,(0,by))
clip=rounded(shot('clipboard'),14*S,1); quick=rounded(shot('quick'),17*S,5)
ans=rounded(shot('pill-answer'),20*S,8)
put(bg,clip,W*.055,H*.12); put(bg,quick,W-quick.width-12*S,by-quick.height-2*S)
save(bg,'hero')
for v,r,i in (('spotlight',16,1),('clipboard',14,1),('chat',12,0),('recordings',12,0),('gallery',14,1)):
    im=rounded(shot(v),r*S,i); m=56*S; b=wall(im.width+2*m,im.height+2*m); put(b,im,m,m); save(b,v)
# Widget windows, in columns of equal width.
cols=(('popup-weather','bar-timer'),('popup-sysload','popup-music'),('quick-page2','popup-calendar'))
G=22*S; ims=[[rounded(shot(v),(17 if v.startswith('quick') else 14)*S,5) for v in c] for c in cols]
cw=[max(i.width for i in c) for c in ims]; ch=[sum(i.height for i in c)+G*(len(c)-1) for c in ims]
m=60*S; b=wall(sum(cw)+G*(len(cols)-1)+2*m,max(ch)+2*m); x=m
for c,w,h in zip(ims,cw,ch):
    y=(b.height-h)//2
    for i in c: put(b,i,x+(w-i.width)//2,y); y+=i.height+G
    x+=w+G
save(b,'widgets')
# The three themes side by side.
ims=[rounded(shot('quick',*o),17*S,5) for o in ((),('light',),('midnight',))]
b=wall(sum(i.width for i in ims)+G*2+2*m,ims[0].height+2*m); x=m
for i in ims: put(b,i,x,m); x+=i.width+G
save(b,'themes')
im=rounded(shot('chat-aliases-list'),12*S,0); m=56*S; b=wall(im.width+2*m,im.height+2*m); put(b,im,m,m); save(b,'aliases')
