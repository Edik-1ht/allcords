from PySide6.QtGui import *
from PySide6.QtCore import *
import numpy as np, wave, subprocess, sys, os, tempfile, math
from pathlib import Path
os.chdir(Path(__file__).resolve().parents[1])
ff=r'C:\Program Files\Kdenlive\bin\ffmpeg.exe'
app=QGuiApplication([])
logo=QImage('rust/assets/logo.png')
def music(path):
 R=48000
 mix=np.zeros((26*R,2))
 rng=np.random.default_rng(108)
 def add(b,sec,fn,pan=0):
  a=int(R*b/2); l=min(int(sec*R),len(mix)-a)
  if l<=0:return
  t=np.arange(l)/R
  v=fn(t)*np.minimum(1,t*500)*np.minimum(1,(t[-1]-t)*70)
  mix[a:a+l]+=v[:,None]*np.array([1-pan,1+pan])
 pi=np.pi
 def note(b,n,vol,pan=0,dec=5):
  f=2*pi*440*2**((n-69)/12)
  add(b,2,lambda t:vol*np.exp(-dec*t)*(np.sin(f*t+.6*np.exp(-9*t)*np.sin(2*f*t))+.24*np.sin(2.003*f*t)+.12*np.sin(3*f*t)),pan)
 for bar in range(13):
  b=bar*4
  ch=[[38,57,60,65,69],[34,53,57,62,65],[41,57,60,64,67],[36,55,58,62,64]][bar%4]
  for i,n in enumerate(ch[1:]):note(b+.035*i,n,.053,(i-1.5)*.24,1.65)
  for off,j in [(0,3),(.75,4),(1.5,2),(2.5,3),(3.25,1)]:
   if b+off<47:
    note(b+off,ch[j]+12,.095,.35*(-1)**j);note(b+off+.75,ch[j]+12,.032,-.35*(-1)**j)
  if b<46:
   for off in [0,1.5,2.75]:note(b+off,ch[0],.26,0,3)
 for b in range(46):
  if b%2==0 or (b%8==7 and b>6):
   add(b,.38,lambda t:.59*np.sin(2*pi*(48*t+2.7*(1-np.exp(-43*t))))*np.exp(-11*t))
  elif b>5:
   add(b,.23,lambda t:.24*(np.diff(rng.normal(size=len(t)+1))*.46+np.sin(1232*t)*.48)*np.exp(-21*t))
  if b>=4:
   add(b+.5,.12,lambda t:.071*np.diff(rng.normal(size=len(t)+1))*np.exp(-35*t),.27*(-1)**b)
 for b in [4,8,14,20,26,32,40,44]:
  add(b-.8,.57,lambda t:np.convolve(rng.normal(size=len(t)),np.ones(11)/11,'same')*.25*np.exp(-((t-.39)/.13)**2))
 for b,n in [(44,69),(44.5,72),(45,77),(46,81)]:note(b,n,.15,0,1.9)
 mix[-R:]*=np.linspace(1,0,R)[:,None]
 with wave.open(str(path),'wb') as f:
  f.setparams((2,2,R,0,'NONE',''));f.writeframes((np.tanh(mix*1.35)*30000).astype('<i2').tobytes())
B='#0a0a0c';W='#f6f6f4';G='#a4a4ab';D='#1b1b1f'
def ease(x):return 1-max(0,min(1,1-x))**4
def move(x,y,s=1,a=0):
 p.save();p.translate(x,y);p.rotate(a);p.scale(s,s)
def back():p.restore()
def box(x,y,w,h,r,c,edge=None,l=1.5):
 p.setBrush(QColor(c));p.setPen(QPen(QColor(edge),l) if edge else Qt.NoPen);p.drawRoundedRect(QRectF(x,y,w,h),r,r)
def txt(v,x,y,h,c=W,mid=True,bold=True,spacing=-.05):
 f=QFont('Segoe UI');f.setPixelSize(int(h));f.setWeight(QFont.Bold if bold else QFont.Medium);f.setLetterSpacing(QFont.AbsoluteSpacing,h*spacing)
 path=QPainterPath();path.addText(0,0,f,v);r=path.boundingRect()
 path.translate(x-(r.center().x() if mid else r.left()),y-r.center().y())
 p.fillPath(path,QColor(c))
def star(x,y,r,c,a=0):
 move(x,y,1,a);q=QPainterPath();q.moveTo(0,-r)
 q.quadTo(2,0,r,0);q.quadTo(0,2,0,r);q.quadTo(-2,0,-r,0);q.quadTo(0,-2,0,-r)
 p.fillPath(q,QColor(c));back()
def mark(x,y,s):
 p.save();path=QPainterPath();rect=QRectF(x-s/2,y-s/2,s,s);path.addRoundedRect(rect,s*.23,s*.23);p.setClipPath(path);p.drawImage(rect,logo);back()
names=['@lune','@milo','@nova','@echo','@onyx','@jade']
def face(i,x,y,s,a=0):
 move(x,y,s/100,a);c=[W,'#44444a','#bcbcc4','#636369','#dddde1','#26262a'][i%6];k=B if i%2==0 else W
 box(-50,-50,100,100,42,c,'#929296',1)
 if i%3==0:
  for dx in [-17,17]:box(dx-6,-17,12,30,6,k)
  star(28,-26,11,k)
 elif i%3==1:
  box(-34,-17,68,35,16,k)
  for dx in [-15,15]:box(dx-4,-10,8,19,4,c)
 else:
  star(-18,-5,18,k);star(18,-5,18,k)
  box(-11,20,22,5,2,k)
 back()
def arrow(x,y,r,c):
 move(x,y,r/100,-45);p.setPen(QPen(QColor(c),10,Qt.SolidLine,Qt.RoundCap,Qt.RoundJoin));p.drawPolyline([QPointF(5,-35),QPointF(40,0),QPointF(5,35)]);p.drawLine(-40,0,40,0);back()
def panel(x,y,s,a,sel,kind=0):
 move(x,y,s,a)
 for j in range(10,0,-1):box(-420-j*3,-286-j*2,840+j*6,584+j*5,32+j*2,'#07000000')
 box(-420,-300,840,600,32,'#111113','#424247',2)
 mark(-365,-250,52);txt('Allcords',-321,-250,29,W,False)
 for j in range(3):box(310+j*28,-256,12,12,6,['#49494e','#828287',W][j])
 box(-395,-204,790,2,1,'#323236')
 if kind==0:
  txt('Mes profils',-367,-151,40,W,False);txt('6  /  30',330,-151,22,G)
  for i,name in enumerate(names):
   X=-375+(i%2)*382;Y=-96+(i//2)*121;chosen=i==sel
   box(X,Y,365,104,22,W if chosen else D,None if not chosen else W)
   face(i,X+54,Y+52,66);txt(name,X+108,Y+50,30,B if chosen else W,False)
   if chosen:arrow(X+313,Y+53,39,B)
 elif kind==1:
  txt('Partager ton écran',-366,-147,37,W,False)
  box(-368,-90,736,56,15,B);box(-122,-86,244,48,13,'#363639')
  for j,v in enumerate(['Applications','Écran entier','Appareils']):txt(v,(j-1)*245,-62,21,W if j==1 else G)
  for i in range(2):
   X=-365+i*373;box(X,0,353,195,13,B,W if i==sel%2 else '#414147',3)
   p.save();p.setClipRect(QRectF(X+5,5,343,185))
   for j in range(16):box(X+32+j*7,24+j*7,300-j*11,300-j*11,150-j*5,'transparent','#eeeeee' if i==0 else '#76767d',2)
   back();txt('Écran '+str(i+1),X,232,24,W,False)
 else:
  face(sel,0,-57,172);txt(names[sel],0,81,57);box(-155,159,310,70,35,W);txt('Changer de compte',0,192,25,B)
 back()
def pointer(x,y):
 move(x,y,1,-12);p.setPen(QPen(QColor(B),4,Qt.SolidLine,Qt.RoundCap,Qt.RoundJoin));p.setBrush(QColor(W));p.drawPolygon([QPointF(*pt) for pt in [(0,0),(6,60),(20,46),(32,70),(45,64),(32,40),(54,39)]]);back()
def rings(x,y,r,c,t):
 for j in range(12):
  u=r+j*32+15*math.sin(t+j*.2);box(x-u,y-u,u*2,u*2,u,'transparent',c,2)
def frame(n,scale=1):
 global p
 im=QImage(int(1920*scale),int(1080*scale),QImage.Format_RGB32);p=QPainter(im);p.scale(scale,scale);p.setRenderHints(QPainter.Antialiasing|QPainter.SmoothPixmapTransform)
 b=n/15;t=b/2
 def bg(c):p.fillRect(0,0,1920,1080,QColor(c))
 def pop(v,x,y,h,c,d):
  q=ease((b-d)*1.23)
  if q:
   p.save();p.setOpacity(q);txt(v,x,y+100*(1-q),h,c);back()
 if b<4:
  bg(W);move(960,540,1+.03*b)
  for i in range(8):
   a=i*math.pi/4+.22*b
   face(i,math.cos(a)*(802-9*b),math.sin(a)*428,153+25*math.sin(i+t),i*42+20*b)
  pop('Trop de',0,-109,210,B,-.28);pop('comptes ?',0,105,215,B,.8);back()
 elif b<8:
  bg(B);rings(960,540,490,'#25252b',t)
  pop('Une seule',960,408,193,W,3.8);pop('appli.',960,628,235,W,4.7)
  star(1460,614,93*ease(b-5),W,b*24);star(426,655,44,W,b*30)
  if b>6.55:
   q=ease((b-6.55)/1.6);panel(960,1540-1000*q,1.35,15*(1-q),0)
 elif b<14:
  bg(W);v=b-8;q=ease(v/1.45)
  panel(960+340*q,540,1.35-.13*q,-5*q,int(v)%6)
  if q>.4:
   pop('Jusqu’à',361,288,92,B,8.3);pop(str(min(30,int(30*ease((v-.3)/2.5)))),360,519,384,B,8.35);pop('profils',357,755,119,B,8.65)
  star(599,374,48*ease(v),B,35*b)
 elif b<20:
  bg(B);v=b-14
  pop('Un clic.',960,194,144,W,13.8)
  for i in range(6):
   j=(i+1)%6;X=960+(i-2)*505-505*ease((v-2)/1.4)
   Y=574+410*(1-ease((v-i*.07)*1.25))
   on=i==(2 if v<2.22 else 3)
   move(X,Y,1.06 if on else .94,(X-960)/120)
   box(-238,-174,476,348,46,W if on else D,'#39393f');face(j,0,-36,168);txt(names[j],0,99,47,B if on else W);back()
  pointer(1580-510*ease(v/2.25),840-171*ease(v/2.25)+18*math.exp(-((v-2.2)*9)**2))
  pop('Et tu changes de profil.',960,907,76,W,16.3)
 elif b<26:
  bg(W);v=b-20
  for i in range(3):
   X=400+i*560;Y=561+60*math.cos(v+i)+850*(1-ease((v-i*.22)/1.45))
   move(X,Y,1,(i-1)*9)
   box(-249,-330,498,660,52,B);face(i,0,-113,231,7*math.sin(v));txt(names[i],0,79,71);txt(['Perso','Travail','Gaming'][i],0,177,40,G);back()
  star(666,842,81,B,24*b);star(1230,217,72,B,-25*b)
 elif b<32:
  bg(B);v=b-26;rings(960,577,411,'#28282d',t)
  for i in [-1,1,0]:
   q=ease((v-abs(i)*.27)/1.9);panel(960+i*(487+24*v)*q,602+abs(i)*45+850*(1-q)-v*11,1.02-abs(i)*.18,i*(9+v),i+2,[0,1,2][i])
 elif b<40:
  bg(W);v=b-32
  pop('Partage',445,387,155,B,31.9);pop('ton écran.',445,555,145,B,32.45)
  if v>3:pop('Passe de l’un à l’autre.',445,737,51,B,35)
  panel(1950-580*ease(v),546,1.12,-4+v*.65,int(v>=4),1)
  pointer(1230+400*ease((v-3)/1.3),655-25*math.sin(v*.7))
 elif b<44:
  bg(B);v=b-40
  move(960,540,.78+.21*ease(v)+.02*v)
  txt('Allcords',0,0,425);back()
  for i in range(8):star(128+235*i,185 if i%2 else 903,(43+23*math.sin(i+t))*ease(v*2),W,i*36+34*b)
 else:
  bg(W);v=b-44
  mark(960,324+130*(1-ease(v*1.6)),252+15*math.sin(v*3)*math.exp(-v))
  pop('Allcords',960,602,178,B,44.38);pop('Tes profils Discord au même endroit.',960,769,54,B,45)
  q=ease(v-1.6)
  if q:
   p.setOpacity(q);box(793,860,334,76,38,B);txt('Pour Windows',960,897,34,W)
 p.end();return im
if __name__=='__main__':
 if 'test' in sys.argv:
  out=QImage(1440,1080,QImage.Format_RGB32);p0=QPainter(out)
  for i,b in enumerate([2,6,7.8,11,15.8,18,24,30,34,38,43,50]):p0.drawImage(i%3*480,i//3*270,frame(round(b*15),.25))
  p0.end();out.save('tools/planche.jpg',quality=95)
 else:
  with tempfile.TemporaryDirectory() as td:
   wav=Path(td)/'music.wav';music(wav)
   proc=subprocess.Popen([ff,'-v','error','-n','-f','rawvideo','-pix_fmt','bgra','-s','1920x1080','-r','30','-i','-', '-i',str(wav),'-c:v','libx264','-threads','6','-preset','veryfast','-crf','16','-pix_fmt','yuv420p','-c:a','aac','-b:a','192k','-movflags','+faststart','Allcords-trailer.mp4'],stdin=subprocess.PIPE)
   for n in range(780):
    im=frame(n);proc.stdin.write(im.constBits())
   proc.stdin.close();sys.exit(proc.wait())

