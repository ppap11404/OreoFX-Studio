# SPDX-License-Identifier: GPL-3.0-only
"""Generate editable Sculta source for the three v10 effect demonstration props.
Coordinates are in metres with +Y forward, +Z up. Each named watertight
part survives the Sculta --scene handoff. Assignments also encode rig group,
finish and a part name for the optional Blender material/animation pass.
"""
from math import sin, cos, radians, sqrt, degrees, acos, atan2, pi
from pathlib import Path

ROOT = Path(__file__).resolve().parent
script = []
names = set()


def begin(title):
    names.clear()
    script[:] = ["# SPDX-License-Identifier: GPL-3.0-only", f"# {title}", "# Workbench 10 original reference prop",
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


def tank():
    begin("ARDENT  /  TWIN-BORE ASSAULT TANK")
    section("Protected hull and sloped front plate")
    deck("Hull__shadow__keel",[(.20,0,0,1.48,2.68,.28),(.74,0,0,1.70,2.89,.25)])
    deck("Hull__green__deck",[(.66,0,-.08,1.76,2.95,.33),(1.13,0,-.09,1.99,3.08,.34),
                              (1.54,0,-.32,1.84,2.65,.32)])
    deck("Hull__sage__plate",[(1.49,0,-.31,1.8,2.64,.27),(1.61,0,-.34,1.73,2.55,.26)])
    box("Hull__carbon__glacis",(0,2.677,1.30),(2.78,.76,.11),.035,(-31,0,0))
    box("Hull__sage__lip",(0,2.701,1.32),(2.66,.69,.12),.055,(-31,0,0))
    box("Hull__team__prow",(0,2.709,1.387),(.8,.615,.056),.018,(-31,0,0))
    box("Hull__ivory__prowmark",(0,2.717,1.414),(.20,.59,.045),.012,(-31,0,0))
    box("Hull__steel__bumper",(0,2.956,.933),(2.86,.24,.19),.053)
    box("Hull__dark__frontRecess",(0,3.071,.946),(1.23,.035,.11),.015)
    box("Hull__shadow__rear",(0,-3.105,1.12),(2.78,.135,.57),.042)
    for i in range(8):
        box(f"Hull__steel__rearFin{i}",((i-3.5)*.267,-3.178,1.125),(.105,.083,.43),.017)
    for side,d in (("L",-1),("R",1)):
        section(side+" endless track, road wheels and armored skirt")
        x=1.804*d
        # Side-view track profile in Y,Z. The cross-section is extruded along X.
        outline=[(-3.23,.52),(-2.72,.02),(2.56,.02),(3.22,.54),(3.22,.94),(2.83,1.28),(-2.78,1.28),(-3.23,.967)]
        prism(f"Hull__rubber__belt{side}",outline,-.477,.477,(x,0,0),(90,0,90))
        for i,y in enumerate([-2.55,-1.70,-.85,0,.85,1.70,2.55]):
            z=.53 if i not in (0,6) else .628
            cyl(f"Hull__rubber__wheel{side}{i}",(x+d*.462,y,z),.446,.14,"x",16)
            cyl(f"Hull__rim__wheel{side}{i}",(x+d*.542,y,z),.335,.086,"x",16)
            cyl(f"Hull__dark__wheelHub{side}{i}",(x+d*.602,y,z),.233,.06,"x",12)
            cyl(f"Hull__steel__hubcap{side}{i}",(x+d*.642,y,z),.104,.06,"x",8)
        for i in range(17):
            y=(i-8)*.314
            box(f"Hull__track__shoe{side}{i}",(x,y,.072),(.992,.245,.119),.017)
        for end,j in [("front",1),("aft",-1)]:
            for i in range(4):
                z=(.112+i*.14)
                y=(2.684+i*.18)*j
                box(f"Hull__track__ramp{side}{end}{i}",(x,y,z),(.999,.19,.136),.017,(j*39,0,0))
            for i in range(2):
                box(f"Hull__track__tooth{side}{end}{i}",(x,3.245*j,.73+i*.198),(.993,.16,.146),.018)
        box(f"Hull__carbon__guard{side}",(x,-.02,1.27),(1.128,6.14,.296),.074)
        for i,y in enumerate([-2.23,-.752,.727,2.207]):
            mat="team" if i in (1,2) else "green"
            box(f"Hull__{mat}__skirt{side}{i}",(d*2.327,y,1.012),(.247,1.382,.758),.071)
            box(f"Hull__rim__lip{side}{i}",(d*2.454,y,1.218),(.053,1.12,.064),.015)
            box(f"Hull__{mat}__fender{side}{i}",(x,y,1.451),(1.085,1.39,.217),.061)
            if i in (1,2):
                box(f"Hull__ivory__slash{side}{i}",(d*2.465,y,.946),(.034,.142,.492),.011,(-31*d,0,0))
            else:
                for k in (-1,1):
                    cyl(f"Hull__steel__lock{side}{i}{k+1}",(2.449*d,y+.438*k,.92),.056,.058,"x",6)
        box(f"Hull__team__frontFender{side}",(x,2.932,1.284),(1.088,.409,.323),.059,(-20,0,0))
        box(f"Hull__dark__lightRecess{side}",(x,3.119,1.244),(.754,.139,.203),.029)
        for i in range(2):
            box(f"Hull__lamp__forward{side}{i}",(x+(i-.5)*.327,3.193,1.242),(.262,.042,.134),.016)
        box(f"Hull__dark__hinge{side}",(x,2.31,1.584),(.68,.68,.092),.018)
        for i in range(4):
            box(f"Hull__rim__step{side}{i}",(x,2.105+i*.141,1.655),(.60,.062,.067),.013)
        box(f"Hull__green__hookset{side}",(1.07*d,3.041,.829),(.37,.16,.223),.03)
        pipe(f"Hull__brass__hook{side}",(1.07*d,3.16,.821),.148,.085,.108,"x",12)
        section(side+" rear fuel cylinder and cooling fins")
        box(f"Hull__carbon__fuelsupport{side}",(x,-2.23,1.624),(.898,1.54,.212),.034)
        cyl(f"Hull__sage__drum{side}",(x,-2.245,1.906),.361,1.404,"y",16)
        for i,j in enumerate([-1,1]):
            cyl(f"Hull__dark__brace{side}{i}",(x,-2.245+j*.465,1.906),.382,.112,"y")
        cyl(f"Hull__green__drumcap{side}",(x,-2.955,1.906),.29,.064,"y")
        cyl(f"Hull__steel__fill{side}",(x,-2.22,2.23),.121,.14)
        box(f"Hull__carbon__grille{side}",(.61*d,-2.388,1.616),(1.072,.806,.065),.015)
        for i in range(6):
            box(f"Hull__rim__grille{side}{i}",(.61*d,-2.718+i*.127,1.671),(1.02,.067,.071),.01)
        box(f"Hull__redlight__stop{side}",(x,-3.104,1.26),(.456,.057,.122),.015)
    section("Turret ring, counterweight, split chevron glacis")
    cyl("Hull__carbon__turretseat",(0,-.38,1.627),1.56,.215,"z",32)
    cyl("Turn__rim__bearing",(0,-.38,1.702),1.522,.198,"z",32)
    deck("Turn__carbon__apron",[(1.71,0,-.38,1.45,1.46,.405),(1.885,0,-.35,1.719,1.525,.489)])
    deck("Turn__green__mantle",[(1.854,0,-.35,1.728,1.532,.48),(2.197,0,-.34,1.75,1.57,.49),
                                  (2.661,0,-.478,1.422,1.265,.389)])
    deck("Turn__sage__roof",[(2.63,0,-.484,1.415,1.265,.392),(2.733,0,-.484,1.326,1.205,.35)])
    box("Turn__team__battery",(0,-1.942,2.208),(2.196,.599,.71),.134)
    box("Turn__carbon__rearInset",(0,-2.239,2.208),(1.765,.117,.409),.038)
    for i in range(5):
        box(f"Turn__rim__backRib{i}",((i-2)*.33,-2.293,2.21),(.095,.074,.377),.014)
    for side,d in (("L",-1),("R",1)):
        deck(f"Turn__team__cheek{side}",[
            (1.869,d*1.329,-.01,.517,1.339,.296),(2.216,d*1.332,-.01,.532,1.34,.292),
            (2.62,d*1.174,-.21,.393,1.083,.227)])
        box(f"Turn__team__stripe{side}",(1.125*d,-.45,2.727),(.303,1.747,.05),.017)
        box(f"Turn__ivory__id{side}",(1.127*d,.177,2.761),(.292,.164,.023),.006)
        box(f"Turn__green__reactive{side}",(1.837*d,-.025,2.113),(.123,1.719,.34),.037)
        for i in range(4):
            box(f"Turn__dark__cell{side}{i}",(1.905*d,-.645+i*.411,2.109),(.082,.308,.27),.016)
            cyl(f"Turn__steel__cell{side}{i}",(1.949*d,-.645+i*.411,2.109),.058,.042,"x",8)
        box(f"Turn__dark__cradle{side}",(.595*d,1.103,2.117),(.967,.722,.884),.139)
        cyl(f"Turn__rim__collar{side}",(.595*d,1.395,2.15),.393,.421,"y",16)
        cyl(f"Turn__steel__trunnion{side}",(.595*d,1.482,2.15),.363,.242,"y",16)
        cyl(f"Turn__dark__shield{side}",(.595*d,1.631,2.15),.311,.136,"y",16)
        section(side+" hydraulic gun sleeve, rail and recessed brake")
        g="Gun"+side
        x=.595*d
        cyl(f"{g}__carbon__ram",(x,2.154,2.15),.261,1.366,"y")
        cyl(f"{g}__green__sleeve",(x,2.066,2.15),.281,.702,"y")
        cyl(f"{g}__steel__flange",(x,2.42,2.15),.289,.156,"y")
        cyl(f"{g}__rim__tube",(x,3.941,2.15),.183,3.067,"y")
        cyl(f"{g}__carbon__restraint",(x,2.865,2.15),.259,.432,"y")
        cyl(f"{g}__team__band",(x,2.881,2.15),.266,.218,"y")
        box(f"{g}__steel__rail",(x,3.81,2.318),(.098,1.49,.065),.014)
        cyl(f"{g}__green__thermal",(x,4.436,2.15),.205,.63,"y")
        cyl(f"{g}__ivory__notch",(x,4.552,2.15),.215,.117,"y")
        cyl(f"{g}__carbon__brake",(x,5.051,2.15),.282,.756,"y",8)
        pipe(f"{g}__rim__muzzle",(x,5.498,2.15),.297,.197,.322,"y",8)
        cyl(f"{g}__black__bore",(x,5.419,2.15),.191,.031,"y",12)
        pipe(f"{g}__steel__crown",(x,5.646,2.15),.305,.197,.073,"y",8)
        for i in range(3):
            box(f"{g}__black__vent{i}",(x+d*.267,4.849+i*.187,2.15),(.045,.091,.193),.014)
            box(f"{g}__dark__ventTop{i}",(x,4.849+i*.187,2.42),(.178,.094,.046),.011)
    section("Command cupola, sensor array and whip aerial")
    cyl("Turn__dark__cupolaseal",(-.483,-.755,2.737),.567,.108,"z",20)
    cyl("Turn__green__cupola",(-.483,-.755,2.858),.496,.245,"z",16)
    cyl("Turn__team__hatch",(-.483,-.755,3.016),.442,.10,"z",16)
    cyl("Turn__ivory__disc",(-.483,-.755,3.069),.273,.018,"z",16)
    cyl("Turn__dark__disc",(-.483,-.755,3.085),.191,.024,"z",16)
    box("Turn__rim__ringhandle",(-.483,-.792,3.137),(.321,.075,.081),.018)
    box("Turn__rim__scope",(.535,-.596,2.874),(.664,.789,.366),.077)
    box("Turn__dark__scope",(.535,-.208,2.889),(.572,.141,.268),.044)
    box("Turn__cyan__optic",(.535,-.126,2.89),(.442,.04,.122),.015)
    box("Turn__ivory__marking",(.535,-.827,3.058),(.297,.117,.033),.01)
    cyl("Turn__dark__aerial",(.964,-1.501,2.778),.111,.242,"z",10)
    post("Turn__rim__mast",(.964,-1.501,2.854),(.964,-1.72,3.783),.022)
    cyl("Turn__lamp__tip",(.964,-1.72,3.785),.04,.109,"z",8)
    for s,d in (("L",-1),("R",1)):
        box(f"Turn__ivory__chevron{s}",(.234*d,.302,2.75),(.55,.151,.031),.011,(0,0,-34*d))
    emit("Ardent")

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


def handrail(group,name,points,height,radius,mat="steel",mid=True,closed=False):
    for i,p in enumerate(points):
        x,y,z=p
        post(f"{group}__{mat}__{name}post{i}",p,(x,y,z+height),radius)
        if i+1>=len(points) and not closed:
            break
        a=points[(i+1)%len(points)]
        for k,h in enumerate((height,height*.46) if mid else (height,)):
            post(f"{group}__{mat}__{name}bar{i}level{k}",(x,y,z+h),
                 (a[0],a[1],a[2]+h),radius*(1.04 if k==0 else .62))


def tower():
    begin("KESTREL  /  COASTAL WARNING RELAY")
    section("Stepped reinforced foundation with corner anchor lugs")
    deck("KBase__track__skirt",[(0,0,0,2.07,2.07,.53),(.16,0,0,2.04,2.04,.51)])
    deck("KBase__concrete__plinth",[(.14,0,0,1.94,1.94,.45),(.55,0,0,1.83,1.83,.42)])
    deck("KBase__carbon__hinge",[(.53,0,0,1.69,1.69,.30),(.72,0,0,1.51,1.51,.28)])
    deck("KBase__rim__pad",[(.68,0,0,1.43,1.43,.29),(.85,0,0,1.38,1.38,.24)])
    cyl("KBase__dark__gasket",(0,0,.92),.87,.19)
    cyl("KBase__steel__thrust",(0,0,1.08),.77,.18)
    for k,a in facades():
        panel=wall("KBase",k,a)
        panel("shadow","face",0,1.901,.33,1.87,.092,.31,.032,14)
        for i in range(9):
            panel("yellow","hazard"+str(i),-.785+.196*i,1.956,.34,.09,.034,.238,0,14,26)
        panel("track","corner",1.31,1.31,.55,.68,.77,.59,.074)
        panel("team","toe",1.31,1.31,.87,.58,.69,.21,.044)
        panel("steel","latch",1.31,1.31,.995,.35,.44,.095,.028)
        cyl("KBase__carbon__lug"+k,polar(1.31,1.31,1.075,a),.112,.102,"z",6)
        panel("rim","sill",0,1.46,.715,1.83,.28,.12,.022)
        panel("black","lock",0,1.582,.59,.84,.091,.182,.035)
        panel("lamp","light",0,1.64,.595,.53,.022,.07)
    section("Lower trestle under compression, recessed service lift and twin risers")
    box("Legs__carbon__elevator",(0,0,2.26),(1.08,1.08,2.44),.09)
    for k,a in facades():
        panel=wall("Legs",k,a)
        panel("rim","shaft",0,.551,2.22,.65,.082,1.97,.027)
        panel("shadow","slot",0,.606,2.22,.452,.032,1.83)
        for i in range(6):
            panel("steel","intake"+str(i),0,.629,1.52+i*.256,.38,.05,.088)
        p=polar(.99,.99,1.,a)
        q=polar(.81,.81,3.31,a)
        post("Legs__steel__column"+k,p,q,.163,8)
        post("Legs__scarlet__jack"+k,p,polar(.932,.932,1.93,a),.228,8)
        post("Legs__rim__collar"+k,polar(.928,.928,1.85,a),polar(.92,.92,2.028,a),.248)
        post("Legs__team__cap"+k,polar(.84,.84,2.87,a),q,.189)
        post("Legs__rim__brace"+k,polar(-.965,.957,1.384,a),polar(.81,.838,3.19,a),.071,6)
        post("Legs__rim__tie"+k,polar(.953,.918,1.577,a),polar(-.81,.78,3.169,a),.058,6)
        cyl("Legs__brass__pin"+k,polar(-.032,.916,2.34,a),.135,.144,"z",10,(90,0,a))
        if k in "EW":
            for i in range(2):
                cyl("Legs__copper__riser"+k+str(i),polar(-.21+i*.42,.736,2.18,a),.108,2.23)
    deck("Legs__dark__rubber",[(3.205,0,0,1.11,1.11,.19),(3.45,0,0,1.264,1.264,.245)])
    deck("Legs__team__girdle",[(3.361,0,0,1.29,1.29,.236),(3.585,0,0,1.29,1.29,.236)])
    deck("Legs__steel__ledge",[(3.58,0,0,1.276,1.276,.24),(3.665,0,0,1.255,1.255,.22)])
    for k,a in facades():
        panel=wall("Legs",k,a)
        panel("dark","clamp",0,1.289,3.494,.88,.081,.138,.029)
        for i in range(3):panel("lamp","marker"+str(i),-.225+i*.225,1.338,3.494,.153,.023,.058)
    # These faces become exposed as the joint opens.
    cyl("Legs__shadow__face",(0,0,3.665),.913,.045)
    pipe("Legs__rim__seat",(0,0,3.708),.832,.657,.081)
    cyl("Legs__carbon__coupling",(0,0,3.734),.542,.11,"z",8)
    pipe("Legs__brass__ring",(0,0,3.805),.408,.278,.055)
    for i in range(8):
        cyl(f"Legs__carbon__bolt{i}",polar(0,.775,3.768,i*45),.069,.08,"z",6)
    section("High tension housing with exposed insulators, pre-cut shear joint")
    cyl("Lift__track__gearbox",(0,0,4.476),.733,1.702,"z",12)
    for i in range(6):
        cyl(f"Lift__slate__disc{i}",(0,0,3.842+i*.232),.798,.14,"z",12)
    for k,a in facades():
        panel=wall("Lift",k,a)
        post("Lift__rim__strut"+k,polar(.819,.819,3.572,a),polar(1.051,1.051,5.347,a),.13)
        post("Lift__scarlet__diagonal"+k,polar(-.819,.858,3.677,a),polar(1.051,1.092,5.318,a),.079)
        panel("steel","lug",.81,.81,3.743,.38,.38,.211,.049)
        panel("team","cap",1.066,1.066,5.065,.346,.346,.44,.04)
        if k in "NS":
            for i in range(2):
                x=-.24+i*.48
                cyl(f"Lift__copper__post{k}{i}",polar(x,.877,4.436,a),.095,1.38,"z",10)
                for j in range(4):
                    cyl(f"Lift__ivory__porcelain{k}{i}d{j}",polar(x,.877,4.31+j*.17,a),.148,.10,"z",10)
        else:
            for d in (-.33,.33):
                panel("yellow","ladder"+("A" if d<0 else "B"),d,1.342,4.579,.052,.075,1.899)
            for i in range(7):
                panel("rim","rung"+str(i),0,1.34,3.734+i*.261,.71,.056,.056)
    section("Octagonal observation cabin and cantilevered open walkway")
    deck("Cabin__dark__underside",[(5.147,0,0,1.12,1.12,.34),(5.505,0,0,1.675,1.675,.39)])
    deck("Cabin__rim__walkway",[(5.455,0,0,1.744,1.744,.404),(5.602,0,0,1.744,1.744,.404)])
    deck("Cabin__team__stripe",[(5.417,0,0,1.704,1.704,.404),(5.496,0,0,1.704,1.704,.404)])
    deck("Cabin__sage__sill",[(5.578,0,0,1.24,1.24,.31),(6.04,0,0,1.31,1.31,.34)])
    deck("Cabin__dark__belt",[(5.998,0,0,1.319,1.319,.32),(6.146,0,0,1.334,1.334,.33)])
    deck("Cabin__glass__windows",[(6.139,0,0,1.24,1.24,.277),(6.803,0,0,1.414,1.414,.352)])
    deck("Cabin__track__eaves",[(6.766,0,0,1.52,1.52,.42),(6.916,0,0,1.54,1.54,.42)])
    deck("Cabin__team__crown",[(6.90,0,0,1.53,1.53,.42),(7.148,0,0,1.435,1.435,.38)])
    deck("Cabin__ivory__parapet",[(7.129,0,0,1.447,1.447,.4),(7.231,0,0,1.399,1.399,.355)])
    deck("Cabin__green__roof",[(7.212,0,0,1.316,1.316,.29),(7.31,0,0,1.26,1.26,.26)])
    cyl("Cabin__rim__airplate",(0,0,5.128),1.061,.093,"z",12)
    cyl("Cabin__track__outer",(0,0,5.069),.911,.067)
    pipe("Cabin__brass__lip",(0,0,5.004),.824,.752,.094)
    cyl("Cabin__black__well",(0,0,5.023),.753,.042)
    for i in range(7):
        y=(i-3)*.187
        box(f"Cabin__rim__grate{i}",(0,y,4.989),(1.862*sqrt(.495-y*y),.078,.055),.009)
    rail=[]
    for k,a in facades():
        panel=wall("Cabin",k,a)
        for i,u in enumerate((-.987,-.335,.335,.987)):
            panel("steel" if i in (0,3) else "carbon","mullion"+str(i),u,1.339,6.441,
                  .135 if i in (0,3) else .054,.091,.79,.016,-14)
        panel("steel","sunband",0,1.393,6.652,2.032,.04,.034)
        panel("shadow","vent",0,1.304,5.797,1.34,.08,.27,.037)
        for i in range(5):
            panel("rim","blade"+str(i),-.488+i*.244,1.364,5.80,.11,.052,.182)
        panel("black","badge",0,1.534,7.006,.64,.059,.148,.019)
        panel("lamp","cowl",0,1.568,7.033,.486,.03,.056)
        panel("team","sconce",1.49,1.49,5.659,.224,.224,.288,.036)
        cyl("Cabin__lamp__warning"+k,polar(1.49,1.49,5.884,a),.088,.18,"z",10)
    for a in (0,-90,180,90):
        rail += [polar(x,1.692,5.591,a) for x in (-1.31,0,1.31)]
    handrail("Cabin","safety",rail,.405,.021,"yellow",True,True)
    section("Roof: power enclosure, operator port, roof marker, aerial cluster")
    box("Cabin__carbon__exchanger",(.925,.163,7.412),(.454,1.57,.283),.045)
    for i in range(9):
        box(f"Cabin__steel__fin{i}",(.925,-.421+i*.146,7.552),(.347,.071,.076),.019)
    box("Cabin__dark__hatch",(-.47,.873,7.321),(1.07,.489,.094),.037)
    box("Cabin__ivory__lid",(-.47,.873,7.388),(.888,.35,.093),.036)
    for i,z in enumerate((9.828,8.808)):
        x=-1.016+i*.202
        y=-1.046
        cyl(f"Cabin__rim__an{i}",(x,y,(7.39+z)/2),.027,z-7.39,"z",8)
        cyl(f"Cabin__carbon__base{i}",(x,y,7.493),.098,.413)
        cyl(f"Cabin__sand__tip{i}",(x,y,z),.046,.199,"z",8)
    box("Cabin__track__foot",(-.925,-1.049,7.329),(.524,.454,.176),.034)
    cyl("Cabin__redlight__beacon",(-1.016,-1.046,9.979),.064,.135,"z",8)
    section("Inclined phased-array antenna, gimbal, standoff spars and feed")
    cyl("Cabin__black__bearing",(0,-.16,7.386),.641,.177)
    cyl("Cabin__steel__hub",(0,-.16,7.557),.521,.237)
    cyl("Cabin__team__yoke",(0,-.16,7.712),.379,.15)
    for k,d in (("P",-1),("S",1)):
        box("Dish__rim__yoke"+k,(d*.319,-.184,8.052),(.108,.406,.78),.041,(-12,0,0))
        cyl("Dish__yellow__pin"+k,(d*.422,-.237,8.254),.163,.146,"x")
    cyl("Dish__carbon__trunnion",(0,-.223,8.267),.251,.782,"x")
    # Dish local +Z tips toward the viewer. Two nested conical shells
    # separate its pale face from the backing and feed bracket.
    center=(-.052,.073,8.455)
    tilt=-58
    def dish(u,v,w):
        return (center[0]+u,center[1]+v*cos(radians(tilt))-w*sin(radians(tilt)),
                center[2]+v*sin(radians(tilt))+w*cos(radians(tilt)))
    def ellipse(rx,ry):
        return [(rx*cos(i*pi/12),ry*sin(i*pi/12)) for i in range(24)]
    loft("Dish__carbon__dome",[(-.294,ellipse(.409,.321)),(-.114,ellipse(.946,.674)),
                                (.204,ellipse(1.29,.971))],center,(tilt,0,0),24)
    loft("Dish__ivory__radome",[(.176,ellipse(1.306,.976)),(.252,ellipse(1.337,.998)),
                                 (.328,ellipse(1.223,.923))],center,(tilt,0,0),24)
    for i,v in enumerate((-.555,-.271,.271,.555)):
        box(f"Dish__sage__slat{i}",dish(0,v,.333),(1.732 if i in (0,3) else 2.134,.027,.014),0,(tilt,0,0))
    for i in range(3):
        a=radians(i*120+90)
        post(f"Dish__track__stay{i}",dish(1.096*cos(a),.802*sin(a),.326),dish(0,0,1.103),.026)
    cyl("Dish__scarlet__feed",dish(0,0,1.049),.161,.278,"z",12,(tilt,0,0))
    cyl("Dish__cyan__probe",dish(0,0,1.218),.108,.097,"z",12,(tilt,0,0))
    emit("Kestrel")




def destroyer():
    begin("BREAKWATER  /  FAST MISSILE DESTROYER   (display scale 1:10)")
    section("Flared bow, knuckle and clipped transom. Water plane z=0.")
    def profile(w=1.,length=1.,stern=1.):
        side=[(.894,-5.99),(1.041,-5.67),(1.116,-4.06),(1.199,-2.37),
              (1.259,-1.14),(1.257,1.317),(1.182,2.653),(.974,3.972),
              (.75,4.951),(.429,5.862),(.162,6.435)]
        p=[(x*w,y*(length if y>0 else stern)) for x,y in side]
        return p+[(0,6.751*length)]+[(-x,y) for x,y in reversed(p)]
    def hull(mat,label,layers):
        loft("Ship__"+mat+"__"+label,
             [(z,profile(w,l,s)) for z,w,l,s in layers],segs=46)
    hull("oxide","draft",[(-.069,.78,.872,.941),(.014,.871,.897,.957)])
    hull("black","boot",[(.01,.871,.897,.957),(.104,.901,.915,.969)])
    hull("navy","water",[(.098,.901,.915,.969),(.417,.98,.974,.987)])
    hull("blue","speedline",[(.377,.973,.967,.984),(.516,1,.99,.993)])
    hull("slate","plate",[(.506,1,.99,.993),(.764,1.025,1,1)])
    hull("ice","lip",[(.752,1.033,1.003,1),(.824,1.033,1.003,1)])
    hull("deck","flightdeck",[(.821,.982,.993,.996),(.858,.982,.993,.996)])
    section("Protected bow, capstans, fairleads, anchor chain and jackstaff")
    prism("Ship__navy__forescuttle",[(-.627,4.67),(.627,4.67),(.392,5.72),(0,6.27),(-.392,5.72)],.851,.867)
    for k,d in (("P",-1),("S",1)):
        for i,(x,y) in enumerate(((.484,4.884),(.341,5.563),(.181,5.98))):
            cyl(f"Ship__carbon__mooring{k}{i}",(d*x,y,.915),.077,.131,"z",10)
            cyl(f"Ship__steel__cleat{k}{i}",(d*x,y,.994),.084,.046,"z",10)
        post("Ship__rim__chain"+k,(d*.484,4.884,.908),(d*.168,5.98,.908),.031)
        box("Ship__steel__hawse"+k,(d*.53,5.575,.57),(.055,.357,.146),.019,(0,4*d,21*d))
        box("Ship__black__eye"+k,(d*.561,5.575,.571),(.04,.22,.082),.014,(0,4*d,21*d))
        post("Ship__carbon__anchor"+k,(d*.582,5.564,.551),(d*.605,5.546,.36),.037)
        box("Ship__rim__fluke"+k,(d*.601,5.541,.371),(.069,.296,.053),.013,(0,2*d,22*d))
        handrail("Ship","bow"+k,[(d*x,y,.848) for x,y in
                 ((.916,4.006),(.786,4.677),(.506,5.404),(.237,6.108),(.067,6.389))],.154,.012,mid=False)
    cyl("Ship__steel__jack",(0,6.377,1.135),.025,.617,"z",8)
    cyl("Ship__lamp__nose",(0,6.377,1.469),.041,.091,"z",8)
    box("Ship__ice__windlass",(0,5.199,.942),(.353,.269,.164),.027)
    cyl("Ship__track__spindle",(0,5.199,1.057),.112,.079)
    section("Armored twin 127 mm mount. Bores are open-ended collars.")
    cyl("Ship__dark__well",(0,3.917,.917),.637,.177,"z",16)
    cyl("Ship__steel__race",(0,3.917,1.025),.568,.097,"z",16)
    deck("Fore__slate__shield",[(1.046,0,3.932,.586,.556,.177),(1.34,0,3.915,.57,.549,.16),
                                (1.623,0,3.791,.451,.397,.11)])
    deck("Fore__ice__cap",[(1.595,0,3.794,.462,.412,.119),(1.683,0,3.763,.412,.363,.116)])
    box("Fore__blue__bar",(0,3.74,1.687),(.794,.207,.019))
    for k,d in (("P",-1),("S",1)):
        x=.154*d
        box("Fore__black__port"+k,(x,4.377,1.332),(.231,.263,.304),.061,(-18,0,0))
        cyl("Fore__track__breech"+k,(x,4.589,1.34),.097,.44,"y",12)
        cyl("Fore__ice__barrel"+k,(x,5.094,1.34),.059,.896,"y",12)
        cyl("Fore__carbon__brake"+k,(x,5.556,1.34),.071,.167,"y",12)
        pipe("Fore__steel__collar"+k,(x,5.671,1.34),.069,.049,.082,"y",12)
        cyl("Fore__black__bore"+k,(x,5.643,1.34),.05,.01,"y",12)
        cyl("Fore__rim__pin"+k,(d*.574,3.987,1.33),.18,.072,"x",12)
        cyl("Fore__blue__boss"+k,(d*.612,3.987,1.33),.121,.049,"x",12)
    section("Forward launch cells and protected magazines")
    deck("Ship__navy__foremag",[(.844,0,2.697,.858,.53,.091),(.967,0,2.697,.781,.491,.077)])
    box("Ship__carbon__recess",(0,2.697,.976),(1.442,.851,.061),.025)
    for j in range(3):
        for i in range(6):
            x=-.593+i*.237
            y=2.429+j*.27
            box(f"Ship__ice__cell{i}r{j}",(x,y,1.016),(.198,.229,.042),.014)
            if j==0:
                box(f"Ship__yellow__tab{i}",(x,y-.086,1.042),(.137,.027,.018))
    section("Low-observable bridge and wing consoles")
    deck("Ship__slate__upper",[(.851,0,-.013,.981,2.113,.241),(1.214,0,-.013,.88,2.,.241)])
    deck("Ship__ice__chine",[(1.188,0,-.013,.896,2.017,.249),(1.306,0,-.013,.836,1.971,.213)])
    deck("Ship__ice__bridge",[(1.276,0,1.045,.79,.897,.214),(1.761,0,1.126,.679,.674,.178)])
    deck("Ship__navy__deckline",[(1.724,0,1.109,.752,.741,.211),(1.807,0,1.109,.813,.758,.211)])
    deck("Ship__glass__panorama",[(1.804,0,1.104,.736,.695,.195),(2.109,0,1.112,.796,.767,.228)])
    deck("Ship__dark__guard",[(2.097,0,1.111,.849,.817,.264),(2.179,0,1.111,.848,.825,.253)])
    deck("Ship__ice__roof",[(2.174,0,1.115,.848,.826,.252),(2.241,0,1.091,.795,.755,.221)])
    deck("Ship__blue__roofband",[(2.227,0,1.076,.642,.627,.202),(2.251,0,1.076,.639,.612,.202)])
    for i in range(5):
        box(f"Ship__steel__mullion{i}",(-.527+i*.263,1.842,1.967),(.034,.054,.337),.008,(-14,0,0))
    for k,d in (("P",-1),("S",1)):
        for i in range(4):
            box(f"Ship__steel__beam{k}{i}",(d*.77,.621+i*.32,1.954),(.064,.036,.323),.008,(0,10*d,0))
        box("Ship__slate__wing"+k,(d*.842,.776,1.761),(.463,.657,.124),.037)
        box("Ship__ice__baffle"+k,(d*1.031,.77,1.849),(.051,.636,.166),.013)
        box("Ship__blue__mark"+k,(d*.781,1.183,1.392),(.057,.906,.128),.015,(0,-12*d,0))
        cyl("Ship__rim__buoy"+k,(d*.905,.796,1.924),.079,.207)
        color="redlight" if k=="P" else "cyan"
        cyl("Ship__"+color+"__nav"+k,(d*.905,.796,2.058),.084,.083)
        for i in range(3):
            x=.984*d
            y=.445+i*.648
            box(f"Ship__navy__access{k}{i}",(x,y,1.026),(.048,.436,.162),.012,(0,-13*d,0))
            box(f"Ship__steel__pull{k}{i}",(x*1.014,y+.101,1.052),(.027,.073,.035))
        # Plate number in modular bars, distinct on both sides of the hull.
        for i,digit in enumerate(("1","7")):
            px=d*1.303
            py=1.405+i*.24*d
            box(f"Ship__chalk__num{k}{i}",(px,py,.631),(.019,.042,.171),.004,(0,3*d,0))
            if digit=="7":box("Ship__chalk__numbar"+k,(px,py-d*.061,.709),(.019,.154,.028))
        handrail("Ship","side"+k,[(d*x,y,.853) for x,y in
                 ((1.061,-3.931),(1.12,-3.015),(1.181,-2.041),(1.212,-1.065),
                  (1.216,-.066),(1.208,.866),(1.187,1.776),(1.101,2.728),(1.00,3.457))],.139,.011,"steel",False)
    section("Integrated mast: octagonal sensor, yardarms, revolving array, beacons")
    deck("Ship__navy__mastblock",[(2.25,0,.827,.367,.346,.088),(2.893,0,.714,.232,.214,.06)])
    deck("Ship__ice__mastface",[(2.395,0,.817,.344,.334,.071),(2.734,0,.746,.293,.267,.055)])
    deck("Ship__ice__collar",[(2.879,0,.713,.291,.274,.06),(2.964,0,.713,.27,.249,.058)])
    box("Ship__glass__panel",(0,1.105,2.581),(.43,.054,.202),.02,(22,0,0))
    box("Ship__rim__boom",(0,.687,2.766),(1.588,.083,.074),.02)
    cyl("Ship__steel__stem",(0,.714,3.031),.107,.243)
    for k,d in (("P",-1),("S",1)):
        box("Ship__glass__sensor"+k,(d*.33,.778,2.58),(.052,.371,.202),.014,(0,-7*d,0))
        post("Ship__steel__brace"+k,(d*.15,.673,2.419),(d*.718,.687,2.748),.028)
        cyl("Ship__carbon__tip"+k,(d*.718,.687,2.948),.031,.406,"z",8)
        cyl("Ship__lamp__lamp"+k,(d*.718,.687,3.165),.031,.086,"z",8)
        cyl("Ship__slate__radbase"+k,(d*.394,1.537,2.357),.13,.218,"z",12)
        cyl("Ship__chalk__radome"+k,(d*.394,1.537,2.504),.116,.136)
    cyl("Scan__dark__motor",(0,.714,3.165),.189,.159)
    box("Scan__blue__case",(0,.714,3.284),(.949,.183,.347),.047)
    box("Scan__ice__shield",(0,.817,3.284),(.857,.054,.26),.019)
    for i in range(5):
        box(f"Scan__slate__vane{i}",(-.313+i*.157,.85,3.284),(.076,.017,.213))
    cyl("Scan__steel__wire",(0,.714,3.587),.021,.352,"z",8)
    cyl("Scan__redlight__top",(0,.714,3.794),.052,.079,"z",8)
    section("Funnel, grouped uptakes, paired decoys and fast rescue launches")
    deck("Ship__navy__uptake",[(1.294,0,-.706,.522,.611,.138),(1.786,0,-.756,.43,.547,.133)])
    deck("Ship__blue__funnel",[(1.74,0,-.746,.45,.555,.133),(2.24,0,-.877,.374,.448,.128)])
    deck("Ship__ice__collarB",[(2.198,0,-.862,.379,.477,.128),(2.294,0,-.885,.398,.451,.127)])
    deck("Ship__carbon__cap",[(2.279,0,-.87,.387,.444,.126),(2.408,0,-.884,.361,.422,.114)])
    for k,d in (("P",-1),("S",1)):
        pipe("Ship__rim__nozzle"+k,(d*.16,-.865,2.421),.135,.1,.088)
        cyl("Ship__black__vent"+k,(d*.16,-.865,2.423),.109,.023)
        for i in range(4):
            box(f"Ship__track__vent{k}{i}",(d*.494,-.701,1.406+i*.088),(.073,.711,.041),.009,(0,-12*d,0))
        for i in range(3):
            y=-1.41+i*.498
            cyl(f"Ship__ivory__flare{k}{i}",(d*.677,y,1.417),.117,.412,"y",10)
            cyl(f"Ship__rim__band{k}{i}",(d*.677,y,1.417),.123,.071,"y",10)
        x=1.073*d
        deck("Ship__rubber__boat"+k,[(.893,x,-1.48,.155,.61,.093),(.999,x,-1.446,.17,.739,.104)])
        deck("Ship__yellow__raft"+k,[(.987,x,-1.446,.172,.739,.116),(1.114,x,-1.446,.151,.699,.117)])
        box("Ship__shadow__boatdeck"+k,(x,-1.495,1.118),(.187,.808,.032),.012)
        for i in range(2):
            box(f"Ship__ice__seat{k}{i}",(x,-1.689+i*.393,1.151),(.234,.088,.066),.018)
    section("Stern close defence and angled anti-ship missile canisters")
    deck("Ship__track__missilebay",[(.843,0,-2.503,.873,.498,.155),(1.096,0,-2.562,.692,.417,.108)])
    for k,d in (("P",-1),("S",1)):
        for i in range(3):
            y=-2.825+i*.253
            x=.534*d
            box(f"Ship__slate__tube{k}{i}",(x,y,1.259),(.849,.222,.242),.029,(0,-18*d,0))
            box(f"Ship__ice__collar{k}{i}",(.825*d,y,1.353),(.076,.234,.248),.011,(0,-18*d,0))
            box(f"Ship__dark__seal{k}{i}",(.945*d,y,1.392),(.053,.179,.192),.019,(0,-18*d,0))
    cyl("Ship__carbon__ciwsbase",(0,-1.763,1.472),.254,.328)
    cyl("Ship__ice__ciws",(0,-1.763,1.734),.198,.249)
    cyl("Ship__chalk__phalanx",(0,-1.763,1.978),.14,.272)
    cyl("Ship__track__chain",(0,-2.046,1.705),.055,.379,"y",10)
    section("Helicopter deck, portable railing and aft navigation lamps")
    deck("Ship__navy__landing",[(.85,0,-4.513,1.024,1.339,.185),(.896,0,-4.513,.993,1.31,.18)])
    pipe("Ship__chalk__ring",(0,-4.576,.898),.819,.763,.013,"z",24)
    for k,d in (("P",-1),("S",1)):
        box("Ship__chalk__h"+k,(d*.274,-4.576,.908),(.094,.856,.015))
        box("Ship__yellow__edge"+k,(d*.891,-4.56,.906),(.049,2.134,.014))
        for i in range(3):
            box(f"Ship__chalk__guide{k}{i}",(d*(.214+i*.243),-5.55,.908),(.147,.051,.011))
        cyl("Ship__steel__bollard"+k,(d*.816,-5.759,.948),.056,.145)
        box("Ship__redlight__lamp"+k,(d*.657,-5.986,.661),(.129,.051,.059))
        handrail("Ship","aft"+k,[(d*x,y,.845) for x,y in
                 ((1.058,-4.215),(1.013,-5.047),(.974,-5.673),(.781,-5.912))],.094,.01,mid=False)
    box("Ship__chalk__cross",(0,-4.576,.908),(.553,.094,.015))
    box("Ship__carbon__transom",(0,-5.977,.666),(.887,.036,.142),.016)
    emit("Breakwater")


if __name__=="__main__":
    tank()
    tower()
    destroyer()
