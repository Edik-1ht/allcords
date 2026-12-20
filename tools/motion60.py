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
 mix=np.zeros((28*R,2))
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
 for bar in range(14):
  b=bar*4
  ch=[[38,57,60,65,69],[34,53,57,62,65],[41,57,60,64,67],[36,55,58,62,64]][bar%4]
  for i,n in enumerate(ch[1:]):note(b+.035*i,n,.053,(i-1.5)*.24,1.65)
  for off,j in [(0,3),(.75,4),(1.5,2),(2.5,3),(3.25,1)]:
   if b+off<51:
    note(b+off,ch[j]+12,.095,.35*(-1)**j);note(b+off+.75,ch[j]+12,.032,-.35*(-1)**j)
  if b<50:
   for off in [0,1.5,2.75]:note(b+off,ch[0],.26,0,3)
 for b in range(51):
  if b%2==0 or (b%8==7 and b>6):
   add(b,.38,lambda t:.59*np.sin(2*pi*(48*t+2.7*(1-np.exp(-43*t))))*np.exp(-11*t))
  elif b>5:
   add(b,.23,lambda t:.24*(np.diff(rng.normal(size=len(t)+1))*.46+np.sin(1232*t)*.48)*np.exp(-21*t))
  if b>=4:
   add(b+.5,.12,lambda t:.071*np.diff(rng.normal(size=len(t)+1))*np.exp(-35*t),.27*(-1)**b)
 for b in [3,7,10,14,18,24,30,34,38,42,46,50]:
  add(b-.8,.57,lambda t:np.convolve(rng.normal(size=len(t)),np.ones(11)/11,'same')*.25*np.exp(-((t-.39)/.13)**2))
 for b,n in [(50,69),(50.5,72),(51,77),(52,81)]:note(b,n,.15,0,1.9)
 for b in (3.4,38.4):
  note(b,83,.145,-.1,7);note(b+.22,88,.13,.15,6)
 for i in range(3):
  add(18+i*4,2.1,lambda t:.051*np.sin(2*pi*((64+9*i)*t+15*t*t)+.64*np.sin(2*pi*133*t))*np.minimum(1,t*9)*np.minimum(1,(2.1-t)*5))
 for b in range(18,30):
  add(b+.25,.1,lambda t:.042*np.diff(rng.normal(size=len(t)+1))*np.exp(-45*t),-.3)
 mix[-R:]*=np.linspace(1,0,R)[:,None]
 with wave.open(str(path),'wb') as f:
  f.setparams((2,2,R,0,'NONE',''));f.writeframes((np.tanh(mix*1.35)*23400).astype('<i2').tobytes())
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

from math import sin,cos,pi,exp
V='#6152ff';L='#d6ff4b';P='#ff83c4';K='#191338';C='#64f7ff'
def smooth(u):
 u=min(1,max(0,u));return u*u*(3-2*u)
def spring(u):return 1-exp(-5*max(0,u))*cos(6*max(0,u))
def poly(c,*pts):
 p.setPen(Qt.NoPen);p.setBrush(QColor(c));p.drawPolygon([QPointF(*q) for q in pts])
def line(x,y,a,b,c,w):
 p.setPen(QPen(QColor(c),w));p.drawLine(QPointF(x,y),QPointF(a,b))
def grad(x,y,w,h,*cs):
 g=QLinearGradient(x,y,x,y+h)
 for i,c in enumerate(cs):g.setColorAt(i/(len(cs)-1),QColor(c))
 p.fillRect(QRectF(x,y,w,h),g)
def glow(x,y,r,c):
 g=QRadialGradient(x,y,r);g.setColorAt(0,QColor(c));q=QColor(c);q.setAlpha(0);g.setColorAt(1,q);p.fillRect(QRectF(x-r,y-r,2*r,2*r),g)
def field(b,c=V):
 if c==V:
  grad(0,0,1920,1080,'#3831d3','#7968ff','#493eef');glow(908+250*sin(b),480,790,'#88bd9bff')
 else:p.fillRect(0,0,1920,1080,QColor(c))
 for i in range(28):
  x=(i*947+b*(80+i*3))%2240-170;y=(i*353+42*sin(b+i))%1150
  if i%3:star(x,y,5+i%6*3,'#aaffffff' if c==V else '#66211746',b*28+i)
  else:line(x,y,x+170,y-80,'#3bffffff',3)
 for i in range(3):
  move(960,540,1,18*sin(b*.45)-30);box(-1250-i*55,-569-i*42,2500+i*110,1138+i*84,540,'transparent','#35ffffff',3);back()
def title(v,x,y,width,c=W,tilt=-5,scale=1):
 if scale<=.001:return
 f=QFont('Arial Black');f.setPixelSize(240);f.setLetterSpacing(QFont.AbsoluteSpacing,-12)
 q=QPainterPath();q.addText(0,0,f,v);r=q.boundingRect();q.translate(-r.center())
 move(x,y,scale*min(width/r.width(),315/r.height()),tilt);p.shear(-.14,0)
 p.translate(0,12);p.fillPath(q,QColor('#45201659'));p.translate(0,-12);p.fillPath(q,QColor(c));back()
def avatar(i,x,y,s,a=0):
 move(x,y,s/200,a);k=[L,P,C,'#ffb03f','#ac94ff','#ff7374'][i%6]
 box(-105,-100,210,210,105,K);box(-102,-102,204,204,102,k,K,6)
 for j in [-1,1]:
  poly(K,(j*77,-12),(j*70,-79),(j*21,-49))
  poly(W,(j*69,-18),(j*62,-63),(j*32,-41))
 box(-76,-50,152,119,53,W,K,7)
 if i%3==1:
  box(-69,-20,138,46,22,K);line(-38,10,-23,-10,C,7);line(-23,10,-8,-10,C,7)
 else:
  for j in [-1,1]:
   if i%3==0:box(31*j-8,-15,16,36,8,K)
   else:star(31*j,2,23,K)
 box(-13,31,26,10,5,K);back()
def notice(b,i,msg):
 move(960,540+20*sin(b*2),.78+.22*spring(b*1.6)+.025*b,-6+2*b)
 box(-662,-173,1324,386,74,'#61200c61');box(-665,-197,1330,386,74,'#171621','#8981b9',4)
 avatar(i,-460,0,242,8*sin(b));txt(names[i],-259,-72,74,[L,P,C][i],False)
 txt('maintenant',460,-70,38,G);txt(msg,-255,53,81,W,False,False)
 back()
def call(b):
 box(54,58,420,316,37,'#e7121022','#665f81',2)
 txt('Salon vocal',99,111,39,W,False)
 for i in range(3):
  y=186+70*i;avatar(i,125,y,52);txt(names[i],179,y,32,W,False)
  for j in range(5):
   h=7+30*abs(sin(b*7+j*2+i))**2;box(354+j*13,y-h/2,7,h,3,L)

def race(b):
 move(960,540,1.12,-3*sin(b*.93));p.translate(-960,-540)
 grad(0,0,1920,550,'#140c42','#6029af','#ff549c','#ffbe71')
 X=960+207*sin(.93*b)
 glow(X,343,447,'#ccff9f3c');box(X-169,177,338,338,169,'#fff6b0')
 for j in range(7):line(X-174,349+j*22,X+174,349+j*22,'#ff8480',j*2+2)
 for i in range(44):
  x=(i*89+X*.42)%2040-80;h=53+(i*137)%int(140+.24*abs((i*89+403)%2040-1040))
  box(x,513-h,76,h,0,'#2a1555' if i<22 else '#160e37')
  line(x,513-h,x+69,513-h,P,3)
  for j in range(3):line(x+12,531-h+j*15,x+45,531-h+j*15,'#9490ef',3)
 grad(0,493,1920,620,'#331961','#130e2f','#4a216b')
 def pt(z,k):return (X+(960-X)*z+sin(b*.93)*440*z*(1-z)+k*1350*z,493+610*z)
 for i in range(28):
  z=i/28;w=(i+1)/28
  for k in [-1,1]:
   poly('#7534ac',pt(z,k),pt(w,k),pt(w,k*2),pt(z,k*2))
   line(*pt(z,k),*pt(w,k),C,4+12*z)
 for i in range(22):
  a=(i-b*3.4)%22;z=1/(.4+a);w=1/(.73+a)
  if z>1.8:continue
  for k in [-1,1]:
   poly('#ddcfff',pt(z,k*.34),pt(w,k*.34),pt(w,k*.37),pt(z,k*.37))
   x,y=pt(z,k*1.08);line(x,y,x,y-640*z,'#281552',36*z);line(x,y,x,y-640*z,P,15*z)
   line(x,y-640*z,x-k*190*z,y-700*z,C,19*z)
 for i in range(35):
  a=i*2.4;r=550+((i*99+b*840)%650);line(X+cos(a)*r,495+sin(a)*r,X+cos(a)*(r+150),495+sin(a)*(r+150),'#77ffd6ff',3)
 move(960+148*sin(.93*b-.75),822+5*sin(b*14),1+.035*sin(b*1.4),2*sin(b))
 glow(0,50,369,'#bfff1670');box(-278,56,556,66,33,'#0e071b')
 for k in [-1,1]:
  box(207*k-43,-28,86,139,15,B)
  poly('#fa3175',(k*203,57),(k*125,57),(k*179,420),(k*341,420))
  poly('#fff397',(k*193,62),(k*140,62),(k*225,237))
 poly('#ff2867',(-286,-46),(-170,-165),(170,-165),(286,-46),(262,67),(-262,67))
 poly('#331439',(-224,-65),(-159,-151),(159,-151),(224,-65))
 poly('#773b88',(-184,-105),(-155,-146),(155,-146),(179,-116))
 box(-301,-95,602,18,6,'#160d31');box(-301,-95,602,5,2,P)
 poly('#270f31',(-281,-35),(281,-35),(238,76),(-238,76))
 for k in [-1,1]:
  line(k*65,-2,k*253,-17,'#ff145f',28);line(k*65,-2,k*253,-17,'#fff5b4',8)
  glow(k*200,-10,98,'#aaff2159')
 box(-69,14,138,44,6,L);txt('ALLCORDS',0,36,22,K)
 back();back()
 call(b);title(str(int(106+115*smooth(b/10)+7*sin(b*2))),1652,853,290,W,-6);txt('KM/H',1690,966,40,L)
def scene(j,u,b):
 field(b,[V,V,V,L,V,B,P,'#241457',V,L,V,V][j])
 if j==0:
  move(960,540, .5+.54*spring(u)+.04*u, -20+7*u);p.shear(-.12+.05*u,0)
  for i in range(10,0,-1):box(-285-i*3,-285+i*4,570,570,129,'#5348c9','#a4a0ff',2)
  mark(0,0,570);star(240,-227,78+22*sin(b*3),W,b*24);back()
 elif j in (1,8):notice(u,1 if j==1 else 0,'Une partie ?' if j==1 else 'La revanche ?')
 elif j==2:
  panel(960,564,1.21+.23*u,-7+u*3,int(u>1.45)*2)
  pointer(1262-491*smooth(u*.7),398+289*smooth(u*.7))
 elif j==3:
  title('CHANGE',960,374,1460,K,-6,spring(u*1.7));title('DE PROFIL.',960,697,1570,V,-6,spring((u-.45)*1.6))
 elif j==4:
  x=smooth((u-1.6)/2)
  panel(1304-344*x,542,1.14+.52*x,-4+4*x,1,1)
  title('LANCE',402-1040*x,397,640,W,-6);title('LE LIVE.',402-1040*x,619,669,L,-6)
  pointer(1180+426*smooth(u*.8)-300*x,682)
 elif j==5:race(u)
 elif j==6:
  for i in range(4):
   x=522+i%2*878;y=295+i//2*490
   move(x,y,.76+.24*spring((u-i*.12)*1.7),0)
   box(-428,-236,856,472,40,[K,V,'#14857f','#eb444f'][i])
   avatar(i,0,-12,237+14*sin(b*6+i),10*sin(b*2+i));txt(names[i],-383,181,37,W,False);back()
 elif j==7:
  for i in range(6):avatar(i,960+878*cos(i*pi/3+b*.28),540+576*sin(i*pi/3+b*.28),160,25*sin(b+i))
  title('DÉJÀ',960,365,820,W,-6,spring(u*2));title('2 HEURES ?',960,673,1220,L,-6,spring((u-.52)*2))
 elif j==9:
  title('JUSQU’À',960,341,1220,K,-5,spring(u*1.5));title('30 PROFILS.',960,683,1640,V,-5,spring((u-.5)*1.5))
 elif j==10:
  title('UNE SEULE',960,360,1540,W,4,spring(u*1.7));title('APPLI.',960,702,1090,L,4,spring((u-.5)*1.7))
 else:
  move(960,540,.88+.12*spring(u)+.009*u)
  mark(-494,-34,271);txt('Allcords',-277,-44,254,W,False);txt('Tes profils Discord sur Windows',0,212,59,W,True,False,-.025);back()

cuts=[0,3,7,10,14,18,30,34,38,42,46,50]
def frame(n,scale=1):
 global p
 b=n/30;j=max(i for i,v in enumerate(cuts) if v<=b);u=b-cuts[j]
 im=QImage(int(1920*scale),int(1080*scale),QImage.Format_RGB32);im.fill(QColor(K));p=QPainter(im);p.scale(scale,scale);p.setRenderHints(QPainter.Antialiasing|QPainter.SmoothPixmapTransform)
 end=cuts[j+1]-b if j<11 else 50
 k=1-smooth(min(end,u)/.54)
 move(960,540,1+.32*k,0);p.translate(-960,-540)
 scene(j,u,b);back()
 if min(u,end)<.42 and j+u>.42:
  idx=j if u<end else j+1
  t=u if u<end else -end
  x=960+8500*t
  if idx%2:move(1920,1080,1,180)
  for off,c in [(230,L),(115,K),(0,[V,P,L][idx%3])]:
   poly(c,(x-1120-off,0),(x+1450+off,0),(x+1120+off,1080),(x-1450-off,1080))
  if idx%2:back()
 p.end();return im
if 'test' in sys.argv:
 out=QImage(1280,900,QImage.Format_RGB32);pp=QPainter(out)
 for i,b in enumerate([1,4,8,11.8,15,17,18.7,20,22,25,28,31,35.6,39,43.5,47.5,51,54,10.25,2.7]):pp.drawImage(i%4*320,i//4*180,frame(round(b*30),1/6))
 pp.end();out.save('tools/motiontest.jpg',quality=96)
else:
 with tempfile.TemporaryDirectory() as td:
  wav=Path(td)/'music.wav';music(wav)
  proc=subprocess.Popen([ff,'-v','error','-n','-f','rawvideo','-pix_fmt','bgra','-s','1920x1080','-r','60','-i','-', '-i',str(wav),'-c:v','libx264','-threads','8','-preset','veryfast','-crf','16','-pix_fmt','yuv420p','-c:a','aac','-b:a','192k','-movflags','+faststart','Allcords-Rush.mp4'],stdin=subprocess.PIPE)
  for n in range(1680):
   im=frame(n);proc.stdin.write(im.constBits())
   if n%240==0:print(n,flush=True)
  proc.stdin.close();sys.exit(proc.wait())


