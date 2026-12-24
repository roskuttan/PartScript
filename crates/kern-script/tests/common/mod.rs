//! Shared by the integration tests; each uses a part of it.
#![allow(dead_code)]
pub mod docs;

use kern_script::{Options, Recorder, Report, Runner, Solid};

pub fn run_with(src: &str, opt: &Options) -> Report<Solid> { Runner::new(Recorder::default()).run(src, opt) }
pub fn run(src: &str) -> Report<Solid> { run_with(src, &Options::default()) }

/// Everything a script printed, one string per line; panics on an error.
pub fn out(src: &str) -> Vec<String> {
    let r = run(src);
    assert!(r.ok(), "{src}\n{r}");
    r.output.into_iter().map(|(_, s)| s).collect()
}

/// `line: message | fix` for every error.
pub fn errors(src: &str) -> Vec<String> {
    run(src).errors.iter().map(|d| format!("{}: {}{}", d.line, d.msg, d.fix.as_ref().map_or(String::new(), |f| format!(" | {f}")))).collect()
}

/// xorshift64* (Vigna 2016), so that failures repeat.
pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    pub fn below(&mut self, n: usize) -> usize { (self.next() >> 33) as usize % n.max(1) }
    pub fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T { let i = self.below(v.len()); &v[i] }
    pub fn chance(&mut self, percent: usize) -> bool { self.below(100) < percent }
}

/// Scripts that use most of the language; seeds for mutation.
pub const SCRIPTS: [&str; 7] = [
    "b=box(80,60,10)\nb.fillet(5,Z)\nb.chamfer(1,top)\nb.hole(6.6,at=grid(2,2,60,40),cbore=[11,6],name=\"mount\")\nb.edges(\"mount\",top)\nb.volume\nexport(b,\"plate.step\")\n",
    "def tower(n,r=5):\n # stacked discs\n t=cylinder(r,2)\n for i in range(1,n):\n  t+=cylinder(r-i*0.5,2).at(z=2*i)\n return t\na=tower(4)\nb=tower(3,r=8).at(30,0,0)\nassert a.volume>0 and b.volume>a.volume\nprint(\"tower\",a.size,f\"{b.volume:.2f}\")\n",
    "w=40;h=20\npts=[[x,y] for x in [-w/2,w/2] for y in [-h/2,h/2] if x+y!=0]\np=rect(w+10,h+10,r=3)-circle(4)-[circle(2).at(q) for q in pts]\nb=p.extrude(6,center=True)\nif len(pts)>1:\n b.fillet(1,top,outer)\nelif w==0:\n pass\nelse:\n b=box(1,1,1)\nb\n",
    "p=path([0,0,0],[0,0,60],[80,0,60],r=30)\nf=cylinder(25,6)\nf.hole(5,at=ring(4,19))\nb=circle(12).sweep(p)+[f,f.rotate(Y,90).at(74,0,60)]\nb-=circle(10).sweep(p)\nb.faces(round,r=[9,13])\n",
    "a=poly([6,0],[30,0],[30,3],arc([24,6],[22,8]),[6,20]).revolve()\nb=a.mirror(Z).at(0,0,-1)\nc=loft(rect(20,20),circle(5).at(0,0,30)).at([[60,0],[90,0]])\nprint(dist(a,b),overlap(a,b),a.valid,a.center)\nx=a&box(100,100,5)\nx.info\n",
    "tools=[]\ni=0\nwhile i<5:\n i+=1\n if i==3: continue\n tools.append(cylinder(1,20).at(10*i,0,-5))\nb=box(200,20,10)-tools\nb.shell(1,top)\nc=b.fillet(0.5,Z,outer) if len(tools)>9 else b\nd=box(10,10,10).around(6,at=[50,0,0])\ns=b.section(Z,5)\ns.area\n",
    "b=box([0,0,0],[30,20,10])\npin=cylinder(3,8).on(b,right).at(0,0,1)\nb+=pin\nb.draft(2,left,front)\nb.edges(pin,right).count\nb.faces(facing([1,0,0]),n=2)\nb.edges(near(0,0,5)).chamfer(1)\nb.offset(0.5)\nb.inside(1,1,1)\nq=slot(30,6).rotate(Z,90).on(XZ).extrude(-5)\nm=ngon(6,across=10).extrude([0,1,8])\n",
];
