// Homogeneous placement keeps outlines and bands independent of the camera.
// Coverage is integrated in SCREEN space, never as source-space pixel area.
struct Projection { owner:u32, selected:u32, padding:vec2u, rows:array<vec4f,8> }
@group(2) @binding(0) var<uniform> projection:Projection;
struct ProjectedVertex {
 @builtin(position) position:vec4f,
 @location(0) @interpolate(flat) color:vec4f,
 @location(1) @interpolate(flat) rows:vec2u,
 @location(2) @interpolate(flat) bands:vec2f,
 @location(3) @interpolate(flat) bbox:vec4f,
 @location(4) @interpolate(flat) placement:vec4f,
 @location(5) @interpolate(flat) matrix:u32,
}
fn homogeneous(p:vec2f,base:u32)->vec3f {
 let q=vec3f(p,1);
 return vec3f(dot(projection.rows[base].xyz,q),dot(projection.rows[base+1u].xyz,q),dot(projection.rows[base+2u].xyz,q));
}
@vertex fn vertex_projective(
 @builtin(vertex_index) id:u32, @location(0) transform:vec4f, @location(1) bbox:vec4f,
 @location(2) raw_clip:vec4f, @location(3) raw_rows:vec2u, @location(4) band_size:vec2f,
 @location(5) color:vec4f, @location(6) transform_id:u32, @location(7) baseline:f32,
)->ProjectedVertex {
 let base=select(0u,4u,projection.selected!=0u && projection.owner==transform_id);
 let lo=transform.xy+bbox.xy*transform.zw;let hi=transform.xy+bbox.zw*transform.zw;
 let source=array<vec2f,4>(lo,vec2f(hi.x,lo.y),hi,vec2f(lo.x,hi.y));
 var lower=vec2f(1e30);var upper=vec2f(-1e30);var visible=true;
 for(var i=0u;i<4u;i++) {
  let h=homogeneous(source[i],base);visible=visible && h.z>0.0 && dot(projection.rows[base+3u].xyz,vec3f(source[i],1))>=0.0;
  let p=h.xy/select(1.0,h.z,h.z!=0.0);lower=min(lower,p);upper=max(upper,p);
 }
 let clip=transformed_clip(raw_clip,transforms[transform_id]);
 lower=max(lower-1.0/viewport.z,clip.xy);upper=max(min(upper+1.0/viewport.z,clip.xy+clip.zw),lower);
 if !visible { upper=lower; }
 let corners=array<vec2f,6>(vec2f(0,0),vec2f(1,0),vec2f(0,1),vec2f(0,1),vec2f(1,0),vec2f(1,1));
 let p=mix(lower,upper,corners[id]);
 return ProjectedVertex(vec4f(p.x/viewport.x*2-1,1-p.y/viewport.y*2,0,1),color,
  vec2u(raw_rows.x,raw_rows.y&0x7fffffffu),band_size,bbox,transform,base);
}
struct ProjectedRoots { values:vec2f,count:u32 }
fn projected_roots(a:f32,b:f32,c:f32)->ProjectedRoots {
 if a==0.0 {if b==0.0 {return ProjectedRoots(vec2f(0),0u);}return ProjectedRoots(vec2f(-c/b),1u);}
 let d=b*b-4.0*a*c;if d<0.0 {return ProjectedRoots(vec2f(0),0u);}
 let q=-0.5*(b+select(-sqrt(d),sqrt(d),b>=0.0));
 if q==0.0 {return ProjectedRoots(vec2f(-b/(2.0*a)),1u);}
 return ProjectedRoots(vec2f(q/a,c/q),2u);
}
// Rational quadratic Green integral, with pixel-boundary roots splitting the
// interval first. Eight-point Gauss integration is used only on the remaining
// smooth visible interval. The host excludes near/horizon crossings.
fn projected_piece(p0:vec3f,p1:vec3f,p2:vec3f,pixel_half:f32)->f32 {
 let a=p0-2.0*p1+p2;let b=2.0*(p1-p0);let c=p0;
 var cuts:array<f32,10>;cuts[0]=0.0;cuts[1]=1.0;var count=2u;
 for(var side=0u;side<4u;side++) {
  let axis=side/2u;let edge=select(-pixel_half,pixel_half,side%2u==1u);
  let roots=projected_roots(a[axis]-edge*a.z,b[axis]-edge*b.z,c[axis]-edge*c.z);
  for(var i=0u;i<roots.count;i++) {let t=roots.values[i];if t>0.0 && t<1.0 {cuts[count]=t;count++;}}
 }
 for(var i=1u;i<count;i++) {var j=i;loop {if j==0u || cuts[j]>=cuts[j-1u] {break;}let t=cuts[j];cuts[j]=cuts[j-1u];cuts[j-1u]=t;j--;}}
 let nodes=array<f32,4>(0.1834346425,0.5255324099,0.7966664774,0.9602898565);
 let weights=array<f32,4>(0.3626837834,0.3137066459,0.2223810345,0.1012285363);
 var area=0.0;
 for(var i=0u;i+1u<count;i++) {
  let mid=(cuts[i]+cuts[i+1u])*0.5;let radius=(cuts[i+1u]-cuts[i])*0.5;
  let h=(a*mid+b)*mid+c;let p=h.xy/h.z;
  if abs(p.y)>pixel_half || p.x<=-pixel_half {continue;}
  if p.x>=pixel_half {
   let start=(a*cuts[i]+b)*cuts[i]+c;let end=(a*cuts[i+1u]+b)*cuts[i+1u]+c;
   area+=2.0*pixel_half*(end.y/end.z-start.y/start.z);continue;
  }
  for(var n=0u;n<4u;n++) {for(var sign_index=0u;sign_index<2u;sign_index++) {
   let t=mid+select(-1.0,1.0,sign_index==1u)*radius*nodes[n];let q=(a*t+b)*t+c;let d=2.0*a*t+b;
   area+=radius*weights[n]*(q.x/q.z+pixel_half)*(d.y*q.z-q.y*d.z)/(q.z*q.z);
  }}
 }
 return area;
}
@fragment fn fragment_projective(v:ProjectedVertex)->@location(0) vec4f {
 let center=v.position.xy/viewport.z;let pixel_half=0.5/viewport.z;
 // Screen-space rays can cross any source band after a projective map.
 // Traverse each curve once; a projected control hull rejects distant curves.
 let first=0u;let last=v.rows.y-1u;
 var area=0.0;
 for(var row=first;row<=last;row++) {
  let index=(v.rows.x+row)*ROW_STRIDE;let start=rows[index];let count=rows[index+1u];
  for(var i=0u;i<count;i++) {
   let q=curves[start+i];if row!=first && q.first_row!=v.rows.x+row {continue;}
   var control=q.p01.zw;if all(control==q.p2) {control=(q.p01.xy+q.p2)*0.5;}
   let local=array<vec2f,3>(q.p01.xy,control,q.p2);var h:array<vec3f,3>;
   for(var j=0u;j<3u;j++) {
    let p=homogeneous(v.placement.xy+local[j]*v.placement.zw,v.matrix);
    h[j]=vec3f(p.xy-center*p.z,p.z);
   }
   if min(min(h[0].y/h[0].z,h[1].y/h[1].z),h[2].y/h[2].z)>pixel_half ||
      max(max(h[0].y/h[0].z,h[1].y/h[1].z),h[2].y/h[2].z)<-pixel_half {continue;}
   area+=projected_piece(h[0],h[1],h[2],pixel_half);
  }
 }
 return v.color*perceptual_coverage(clamp(abs(area)*viewport.z*viewport.z,0.0,1.0),v.color);
}
