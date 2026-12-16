from PIL import Image, ImageDraw
import os
os.makedirs('assets', exist_ok=True)
S=4096; N=1024; k=S/24
img=Image.new('RGBA',(S,S),(0,0,0,0)); d=ImageDraw.Draw(img)
d.rounded_rectangle((0,0,S-1,S-1),radius=int(4.8*k),fill=(210,243,107,255))
d.rounded_rectangle((1.6*k,1.6*k,S-1.6*k,S-1.6*k),radius=int(4.1*k),outline=(244,253,201,150),width=int(0.22*k))
ink=(20,40,31,255); sw=int(1.7*k)
d.rounded_rectangle((4.8*k,6*k,19.2*k,18.5*k),radius=int(2.4*k),outline=ink,width=sw)
d.line((5.6*k,10.2*k,18.4*k,10.2*k),fill=ink,width=sw)
for x in (8.0*k,11.0*k,14.0*k):
    d.ellipse((x-0.45*k,8.0*k-0.45*k,x+0.45*k,8.0*k+0.45*k),fill=ink)
d.line((8*k,14*k,14.5*k,14*k),fill=(23,61,51,150),width=int(0.65*k))
d.line((8*k,16*k,12.3*k,16*k),fill=(23,61,51,110),width=int(0.65*k))
d.ellipse((14.7*k,12.4*k,20.1*k,17.8*k),fill=(23,61,51,255))
lw=int(0.55*k)
d.line((17.4*k,13.65*k,17.4*k,16.55*k),fill=ink,width=lw)
d.line((15.95*k,15.1*k,18.85*k,15.1*k),fill=ink,width=lw)
img=img.resize((N,N),Image.LANCZOS)
img.save('assets/app-icon.png')