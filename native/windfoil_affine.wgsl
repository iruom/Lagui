// Optional retained affine placement. The ordinary/text pipelines do not bind this table.
struct AffinePlacement { linear:vec4f, offset:vec2f, owner:u32, enabled:u32 }
@group(2) @binding(0) var<uniform> affine:AffinePlacement;
fn affine_point(p:vec2f,m:vec4f,b:vec2f)->vec2f { return vec2f(m.x*p.x+m.z*p.y,m.y*p.x+m.w*p.y)+b; }
@vertex fn vertex_affine(
 @builtin(vertex_index) id:u32, @location(0) transform:vec4f, @location(1) bbox:vec4f,
 @location(2) raw_clip:vec4f, @location(3) raw_rows:vec2u, @location(4) band_size:vec2f,
 @location(5) color:vec4f, @location(6) transform_id:u32, @location(7) baseline:f32,
)->Vertex {
 let entry=transforms[transform_id]; let t=entry.placement;
 var m=vec4f(1,0,0,1); var b=vec2f(0);
 if affine.enabled!=0u && affine.owner==transform_id { m=affine.linear; b=affine.offset; }
 let det=m.x*m.w-m.y*m.z;
 let corners=array<vec2f,6>(vec2f(0,0),vec2f(1,0),vec2f(0,1),vec2f(0,1),vec2f(1,0),vec2f(1,1));
 let lo_source=transform.xy+bbox.xy*transform.zw; let hi_source=transform.xy+bbox.zw*transform.zw;
 let a=affine_point(lo_source,m,b)*t.z+t.xy;
 let c=affine_point(hi_source,m,b)*t.z+t.xy;
 let d=affine_point(vec2f(lo_source.x,hi_source.y),m,b)*t.z+t.xy;
 let e=affine_point(vec2f(hi_source.x,lo_source.y),m,b)*t.z+t.xy;
 let margin=1.0/viewport.z; let clip=transformed_clip(raw_clip,entry);
 var lo=max(min(min(a,c),min(d,e))-margin,clip.xy);
 var hi=max(min(max(max(a,c),max(d,e))+margin,clip.xy+clip.zw),lo);
 if det==0.0 { hi=lo; }
 let p=mix(lo,hi,corners[id]); let q=(p-t.xy)/t.z-b;
 let inverse=vec2f(m.w*q.x-m.z*q.y,-m.y*q.x+m.x*q.y)/select(1.0,det,det!=0.0);
 let rc=(inverse-transform.xy)/transform.zw;
 return Vertex(vec4f(p.x/viewport.x*2-1,1-p.y/viewport.y*2,0,1),rc,color,vec2u(raw_rows.x,raw_rows.y&0x7fffffffu),band_size,bbox);
}
struct PixelRoots { values:vec2f, count:u32 }
fn pixel_roots(a:f32,b:f32,c:f32)->PixelRoots {
 if a==0.0 { if b==0.0 { return PixelRoots(vec2f(0),0u); } return PixelRoots(vec2f(-c/b),1u); }
 let disc=b*b-4.0*a*c;
 if disc<0.0 { return PixelRoots(vec2f(0),0u); }
 let q=-0.5*(b+select(-sqrt(disc),sqrt(disc),b>=0.0));
 if q==0.0 { return PixelRoots(vec2f(-b/(2.0*a)),1u); }
 return PixelRoots(vec2f(q/a,c/q),2u);
}
// Exact Green integral between two slanted pixel edges over one monotone-Y curve.
fn pixel_piece(p0:vec2f,p1:vec2f,p2:vec2f,ylo:f32,yhi:f32,left:vec2f,right:vec2f)->f32 {
 let a2=p0-2.0*p1+p2; let a1=2.0*(p1-p0); let rising=p2.y>=p0.y;
 let start=mono_root(a2.y,a1.y,p0.y,p2.y,select(yhi,ylo,rising),rising);
 let end=mono_root(a2.y,a1.y,p0.y,p2.y,select(ylo,yhi,rising),rising);
 if end<=start { return 0.0; }
 var cuts:array<f32,6>; cuts[0]=start; cuts[1]=end; var count=2u;
 let edges=array<vec2f,2>(left,right);
 for(var edge=0u;edge<2u;edge++) {
  let line=edges[edge];
  let roots=pixel_roots(a2.x-line.x*a2.y,a1.x-line.x*a1.y,p0.x-line.x*p0.y-line.y);
  for(var i=0u;i<roots.count;i++) { let v=roots.values[i]; if v>start && v<end { cuts[count]=v;count++; } }
 }
 for(var i=1u;i<count;i++) { var j=i; loop { if j==0u || cuts[j]>=cuts[j-1u] { break; } let t=cuts[j];cuts[j]=cuts[j-1u];cuts[j-1u]=t;j--; } }
 var area=0.0;
 for(var i=0u;i+1u<count;i++) {
  let ta=cuts[i];let tb=cuts[i+1u];let mid=(ta+tb)*0.5;
  let p=(a2*mid+a1)*mid+p0;let xl=left.x*p.y+left.y;let xr=right.x*p.y+right.y;
  if p.x<=xl { continue; }
  if p.x>=xr {
   let ya=(a2.y*ta+a1.y)*ta+p0.y;let yb=(a2.y*tb+a1.y)*tb+p0.y;
   area+=(right.x-left.x)*0.5*(yb*yb-ya*ya)+(right.y-left.y)*(yb-ya);
  } else {
   area+=integrate_inside(vec2f(a2.x-left.x*a2.y,a2.y),vec2f(a1.x-left.x*a1.y,a1.y),p0.x-left.x*p0.y-left.y,ta,tb,0.0);
  }
 }
 return area;
}
fn affine_coverage(v:Vertex,dx:vec2f,dy:vec2f)->f32 {
 let footprint=abs(dx.x*dy.y-dx.y*dy.x);
 if footprint==0.0 { return 0.0; }
 let polygon=array<vec2f,4>((-dx-dy)*0.5,(dx-dy)*0.5,(dx+dy)*0.5,(-dx+dy)*0.5);
 var levels=array<f32,4>(polygon[0].y,polygon[1].y,polygon[2].y,polygon[3].y);
 for(var i=1u;i<4u;i++) { var j=i; loop { if j==0u || levels[j]>=levels[j-1u] { break; } let y=levels[j];levels[j]=levels[j-1u];levels[j-1u]=y;j--; } }
 var area=0.0;
 for(var strip=0u;strip<3u;strip++) {
  let low=levels[strip];let high=levels[strip+1u];if high<=low { continue; }
  let mid=(low+high)*0.5;var left=vec2f(0);var right=vec2f(0);var xmin=1e30;var xmax=-1e30;
  for(var edge=0u;edge<4u;edge++) {
   let a=polygon[edge];let b=polygon[(edge+1u)%4u];
   if mid<min(a.y,b.y) || mid>max(a.y,b.y) || a.y==b.y { continue; }
   let slope=(b.x-a.x)/(b.y-a.y);let line=vec2f(slope,a.x-slope*a.y);let x=slope*mid+line.y;
   if x<xmin { xmin=x;left=line; } if x>xmax { xmax=x;right=line; }
  }
  let first=band_index(v.rc.y+low-v.bbox.y,v.band_size.y,v.row_range.y);
  let last=band_index(v.rc.y+high-v.bbox.y,v.band_size.y,v.row_range.y);
  for(var row=first;row<=last;row++) {
   let index=(v.row_range.x+row)*ROW_STRIDE;let start=rows[index];let count=rows[index+1u];
   for(var i=0u;i<count;i++) {
    let q=curves[start+i];
    if row!=first && q.first_row!=v.row_range.x+row { continue; }
    var control=q.p01.zw;
    if all(control==q.p2) { control=(q.p01.xy+q.p2)*0.5; }
    area+=pixel_piece(q.p01.xy-v.rc,control-v.rc,q.p2-v.rc,low,high,left,right);
   }
  }
 }
 return clamp(abs(area)/footprint,0.0,1.0);
}
@fragment fn fragment_affine(v:Vertex)->@location(0) vec4f {
 let dx=dpdx(v.rc);let dy=dpdy(v.rc);let pixel=max(abs(dx)+abs(dy),vec2f(1e-9));
 if (dx.y==0.0 && dy.x==0.0) || (dx.x==0.0 && dy.y==0.0) { return windfoil_pixel(v,pixel); }
 return v.color*perceptual_coverage(affine_coverage(v,dx,dy),v.color);
}
