# SPDX-License-Identifier: GPL-3.0-only
"""Generate Catenary.sculta, original 30 fps electrical coil emplacement."""
from math import sin, cos, radians, sqrt, degrees, acos, atan2, pi
from pathlib import Path

ROOT = Path(__file__).resolve().parent
script = []
names = set()


def begin(title):
    names.clear()
    script[:] = ["# SPDX-License-Identifier: GPL-3.0-only", f"# {title}", "# Oreo FX Studio 10 / Catenary power defense",
                 "# Run sculta eval --scene --out <name>.white.glb <name>.sculta",
                 "# Part names encode assembly, finish, label. Units are metres.",
                 'units("m")',
                 'def white(obj) = obj | mat("Porcelain",color=(0.84,0.84,0.84),roughness=0.76)',
                 'def plate(x,y,z,r) = box(x,y,z) | bevel(all,r)']


def emit(name):
    text = "\n".join(script)+"\n"
    (ROOT/(name+".sculta")).write_text(text, encoding="utf-8")
    print(name, len(names), "parts")


def section(label):
    script.extend(["", "# "+label])


def f(n):
    return f"{n:.5f}".rstrip("0").rstrip(".") if abs(n)>0.000005 else "0"


def tup(v):
    return "("+",".join(map(f, v))+")"


def points(p):
    return "[" + ",".join(map(tup,p)) + "]"


def part(name,expr,at=(0,0,0),rot=(0,0,0)):
    if name in names or len(name)>61:
        raise ValueError(name)
    names.add(name)
    if any(rot):
        expr += " | rot"+tup(rot)
    if any(at):
        expr += " | move"+tup(at)
    script.append(name+" = white("+expr+")")


def box(name,pos,dim,b=0,rot=(0,0,0)):
    expr="plate"+tup((*dim,b)) if b else "box"+tup(dim)
    part(name,expr,pos,rot)


def cyl(name,pos,r,h,axis="z",segs=16,rot=(0,0,0)):
    part(name,f"cyl({f(r)},{f(h)},axis={axis},segs={segs})",pos,rot)


def pipe(name,pos,r,ri,h,axis="z",segs=16,rot=None):
    if rot is None: rot={"x":(0,90,0),"y":(90,0,0),"z":(0,0,0)}[axis]
    part(name,f"pipe({f(r)},{f(ri)},{f(h)},segs={segs})",pos,rot)


def post(name,a,b,r,seg=8):
    v=[y-x for x,y in zip(a,b)]
    l=sqrt(sum(k*k for k in v))
    rot=(0,degrees(acos(v[2]/l)),degrees(atan2(v[1],v[0])))
    cyl(name,tuple((x+y)/2 for x,y in zip(a,b)),r,l,"z",seg,rot)


def prism(name,outline,z0,z1,pos=(0,0,0),rot=(0,0,0)):
    part(name,"extrude2d("+points(outline)+","+f(z0)+","+f(z1)+")",pos,rot)


def loft(name,levels,pos=(0,0,0),rot=(0,0,0),segs=16):
    pts=",".join(f"({f(z)},{points(ring)})" for z,ring in levels)
    part(name,f"loft([{pts}],segs={segs})",pos,rot)


def chamfer(x,y,w,d,c):
    return [(x-w+c,y-d),(x+w-c,y-d),(x+w,y-d+c),(x+w,y+d-c),
            (x+w-c,y+d),(x-w+c,y+d),(x-w,y+d-c),(x-w,y-d+c)]


def deck(name,levels,seg=16):
    loft(name,[(z,chamfer(x,y,w,d,c)) for z,x,y,w,d,c in levels],segs=seg)


def ring(n,pos,r,small,h,axis="z"):
    pipe(n,pos,r,r-small,h,axis)


def facades():
    # Local wall X points right; wall faces +Y.
    for key,ang in zip("NEWS",[0,-90,90,180]):
        yield key,ang


def polar(x,y,z,angle):
    a=radians(angle)
    return (x*cos(a)-y*sin(a),x*sin(a)+y*cos(a),z)


def wall(group,key,a):
    def panel(mat,label,u,v,z,w,d,h,r=0,rx=0,ry=0):
        box(f"{group}__{mat}__{label}{key}",polar(u,v,z,a),(w,d,h),r,(rx,ry,a))
    return panel



def lathe(name,profile,at=(0,0,0),segments=24,rot=(0,0,0)):
    part(name,f"revolve({points(profile)},segs={segments})",at,rot)


def doughnut(name,z,r,rx,ry,at=(0,0),segments=24):
    part(name,f"torus({f(r)},{f(rx)},segs={segments}) | scale(1,1,{f(ry/rx)})",(*at,z))


def cable(prefix,path,r):
    for i,(a,b) in enumerate(zip(path,path[1:])):
        post(prefix+str(i),a,b,r,10)


def sphere(name,pos,r):
    part(name,f"sphere({f(r)},segs=16)",pos)


def create():
    begin("CATENARY  /  PULSED FIELD EMPLACEMENT")
    section("Tapered foundation, anti-spall skirt and hinged corner feet")
    deck("Base__track__underlay",[(.002,0,0,2.175,2.175,.668),(.164,0,0,2.175,2.175,.668)])
    deck("Base__paving__kerb",[(.155,0,0,2.164,2.164,.652),(.41,0,0,2.031,2.031,.605)])
    deck("Base__shadow__seal",[(.399,0,0,1.94,1.94,.594),(.54,0,0,1.94,1.94,.594)])
    deck("Base__steel__ledge",[(.531,0,0,1.98,1.98,.61),(.628,0,0,1.936,1.936,.599)])
    deck("Base__iron__plinth",[(.626,0,0,1.813,1.792,.589),(1.009,0,0,1.538,1.58,.461)])
    deck("Base__dark__bed",[(1.,0,0,1.49,1.465,.39),(1.127,0,0,1.413,1.405,.364)])
    for k,a in facades():
        plate=wall("Base",k,a)
        plate("dark","grille",0,2.142,.267,1.842,.093,.228,.031,21)
        for i in range(8):
            plate("yellow","chequer"+str(i),-.768+.216*i,2.196,.273,.107,.034,.214,0,21,32)
        plate("dark","heel",1.385,1.385,.784,.812,.748,.411,.078)
        plate("team","cap",1.373,1.373,.937,.693,.681,.366,.084)
        cyl("Base__black__washer"+k,polar(1.423,1.423,1.121,a),.238,.074,"z",12)
        cyl("Base__steel__lug"+k,polar(1.423,1.423,1.204,a),.152,.137,"z",6)
        plate("rim","bumper",0,1.853,.743,1.613,.143,.278,.041,32)
        plate("dark","panel",0,1.916,.756,.893,.079,.212,.025,32)
        plate("lamp","marker",0,1.967,.777,.604,.041,.076,.014,32)
        plate("carbon","cleat",1.048,1.878,.543,.583,.257,.22,.054)
    section("Pressure vessel, armor panels and high voltage switchboards")
    cyl("Base__track__drum",(0,0,2.252),1.297,2.35,"z",16)
    cyl("Base__dark__rim",(0,0,1.34),1.365,.405,"z",16)
    cyl("Base__scarlet__band",(0,0,1.493),1.332,.225,"z",16)
    cyl("Base__iron__cap",(0,0,3.398),1.479,.198,"z",16)
    cyl("Base__steel__gasket",(0,0,3.501),1.401,.113,"z",16)
    for k,d in (("L",-1),("R",1)):
        x=1.414*d
        deck("Base__shadow__box"+k,[(1.046,x,0,.473,1.038,.181),(2.475,x,0,.453,1.037,.183),
                                     (2.999,x,0,.387,.801,.156)])
        deck("Base__team__case"+k,[(1.416,x,0,.477,1.056,.158),(2.332,x,0,.477,1.056,.158),
                                   (2.816,x,0,.407,.844,.148)])
        deck("Base__iron__boxlid"+k,[(2.885,x,0,.389,.798,.144),(3.074,x,0,.365,.751,.14)])
        for j in range(6):
            box(f"Base__steel__coolfin{k}{j}",(x,-.518+j*.205,3.102),(.598,.107,.123),.026)
        box("Base__carbon__vent"+k,(1.903*d,0,1.933),(.081,1.367,.773),.037)
        for i in range(5):
            box(f"Base__rim__louver{k}{i}",(1.957*d,0,1.676+i*.132),(.102,1.163,.061),.016,(0,16*d,0))
        for a in (-1,1):
            b="N" if a>0 else "S"
            box("Base__dark__terminal"+k+b,(x,1.059*a,2.016),(.54,.15,.479),.051)
            for i in range(3):
                box(f"Base__ember__window{k}{b}{i}",(x,1.15*a,1.906+i*.116),(.352,.064,.057),.009)
            cyl("Base__dark__post"+k+b,(x,1.13*a,2.58),.165,.49,"z",10)
            cyl("Base__nickel__spacer"+k+b,(x,1.13*a,2.712),.188,.127,"z",10)
            cyl("Base__redlight__pilot"+k+b,(x,1.13*a,2.873),.102,.224,"z",10)
    for k,a in (("F",0),("A",180)):
        plate=wall("Base",k,a)
        plate("black","switch",0,1.172,2.378,1.721,.399,1.824,.125)
        plate("scarlet","cabinet",0,1.402,2.426,1.648,.202,1.638,.077)
        plate("team","plate",0,1.533,2.44,1.46,.135,1.357,.051)
        plate("shadow","visor",0,1.594,3.008,1.483,.148,.237,.039)
        for j in range(3):
            plate("lamp","bulb"+str(j),-.492+j*.492,1.686,3.017,.291,.04,.087,.011)
        for j in (-1,1):
            lab="P" if j>0 else "S"
            plate("steel","lock"+lab,.726*j,1.592,2.179,.087,.104,.53,.026)
            plate("iron","frame"+lab,.899*j,1.186,2.317,.153,.265,1.924,.043)
        def sign(label,mat,verts,v):
            # Extrude the label with its normal along the switchboard face.
            prism(f"Base__{mat}__{label}{k}",verts,-.015,.015,polar(0,v,2.346,a),(90,0,a))
        sign("caution","shadow",[(-.583,-.452),(.58,-.452),(0,.535)],1.627)
        sign("panel","yellow",[(-.472,-.393),(.472,-.393),(0,.409)],1.663)
        sign("flash","black",[(-.095,.21),(.108,.21),(-.017,-.007),(.15,.016),
                              (-.12,-.34),(-.038,-.095),(-.157,-.117)],1.691)
    section("Exposed bus bars, feed trunk, insulator stacks and return conductors")
    cyl("Base__dark__plate",(0,0,3.649),1.223,.222,"z",16)
    cyl("Base__copper__casing",(0,0,4.148),.773,1.251)
    for i in range(10):
        doughnut(f"Base__{'coil' if i%3==1 else 'brass'}__coil{i}",3.716+i*.108,.781,.082,.053,segments=20)
    for i in range(4):
        ang=45+i*90
        post("Base__steel__rod"+str(i),polar(0,1.048,3.495,ang),polar(0,1.048,4.807,ang),.086)
        cyl("Base__scarlet__bush"+str(i),polar(0,1.048,3.88,ang),.152,.668)
    for k,d in (("P",-1),("S",1)):
        for j,sy in enumerate((-.556,.556)):
            path=[(d*1.57,sy,3.02),(d*1.607,sy,3.871),(d*1.466,sy,4.45),(d*1.08,sy,4.823)]
            cable("Base__"+("copper" if j else "carbon")+"__feed"+k+str(j)+"r",path,.11)
            cyl(f"Base__black__base{k}{j}",(d*1.57,sy,3.232),.213,.26,"z",10)
            cyl(f"Base__brass__cuff{k}{j}",(d*1.579,sy,3.415),.183,.138,"z",10)
    cyl("Base__dark__stator",(0,0,4.783),1.213,.272,"z",20)
    cyl("Base__team__counter",(0,0,4.972),1.105,.222,"z",20)
    cyl("Base__steel__armour",(0,0,5.119),.992,.103,"z",20)
    cyl("Base__insulator__spindle",(0,0,5.682),.493,1.086)
    for i in range(4):
        lathe("Base__"+("enamel" if i%2 else "ceramic")+"__rib"+str(i),
              [(.49,-.069),(.82,-.063),(.832,.031),(.58,.102),(.49,.102)],(0,0,5.266+i*.192))
    cyl("Base__carbon__capB",(0,0,5.965),.876,.199)
    cyl("Base__steel__ram",(0,0,6.279),.654,.561)
    section("Elevator and rotating high-current collar")
    cyl("Anvil__black__sole",(0,0,6.157),.813,.177,"z",20)
    cyl("Anvil__electric__seam",(0,0,6.245),.893,.089,"z",20)
    cyl("Anvil__rim__saddle",(0,0,6.344),1.125,.178,"z",20)
    cyl("Anvil__iron__spin",(0,0,6.507),.857,.322,"z",20)
    cyl("Anvil__brass__hub",(0,0,6.943),.647,.90,"z",20)
    cyl("Anvil__insulator__joint",(0,0,7.127),.527,.7)
    doughnut("Jaws__team__ring",6.587,1.045,.186,.159)
    doughnut("Jaws__nickel__gland",6.756,.912,.109,.064)
    for i in range(8):
        z=i*45
        cyl(f"Jaws__track__nut{i}",polar(0,1.056,6.727,z),.095,.099,"z",6)
        box(f"Jaws__steel__lock{i}",polar(0,1.186,6.591,z),(.211,.091,.26),.031,(0,0,z))
    section("Sweeping fork electrodes and pivot guards")
    for k,d in (("P",-1),("S",1)):
        # An accelerating arm rotates through the collector's azimuth.
        def flank(x,y,z):
            return polar(x*d,y*d,z,8.45)
        p=[flank(.888,0,6.511),flank(1.424,0,6.797),flank(1.69,0,7.46),
           flank(1.656,0,8.25),flank(1.302,0,8.667)]
        for i,(a,b) in enumerate(zip(p,p[1:])):
            post(f"Jaws__iron__arm{k}{i}",a,b,.182 if i!=1 else .244)
            post(f"Jaws__nickel__rail{k}{i}",(a[0],a[1]+.152,a[2]),(b[0],b[1]+.152,b[2]),.064)
            if i:
                cyl(f"Jaws__carbon__bearing{k}{i}",a,.234,.402,"y",12)
                cyl(f"Jaws__{'team' if i<3 else 'brass'}__disk{k}{i}",a,.163,.489,"y",12)
        post("Jaws__team__link"+k,flank(1.687,0,7.524),flank(1.671,0,8.128),.236,8)
        post("Jaws__steel__finger"+k,flank(1.334,0,8.649),flank(1.231,0,8.858),.154)
        post("Jaws__electric__arc"+k,flank(1.331,0,8.668),flank(1.243,0,8.834),.161)
        sphere("Jaws__nickel__ball"+k,flank(1.231,0,8.854),.188)
        sphere("Jaws__arc__tip"+k,flank(1.216,0,8.943),.134)
    section("Copper toroids, ceramic sleeves and the central terminal")
    cyl("Core__track__axis",(0,0,7.706),.527,1.37)
    for i in range(3):
        doughnut(f"Core__{'copper' if i==1 else 'coil'}__collector{i}",
                 7.199+i*.262,.88+.078*i,.157,.114)
        cyl(f"Core__insulator__layer{i}",(0,0,7.208+i*.257),.971+i*.072,.122,"z",20)
    cyl("Core__steel__plug",(0,0,7.943),.714,.201)
    cyl("Core__electric__gate",(0,0,8.046),.573,.14)
    doughnut("Core__nickel__tip",8.216,.856,.186,.169)
    cyl("Core__burnt__rotator",(0,0,8.214),.827,.199)
    cyl("Core__brass__electrode",(0,0,8.506),.289,.41)
    sphere("Core__enamel__globe",(0,0,8.928),.452)
    doughnut("Core__steel__rim",8.934,.432,.049,.072,segments=20)
    cyl("Core__arc__cap",(0,0,9.343),.204,.094,"z",16)
    emit("Catenary")


if __name__=="__main__":
    create()
