use crate::{gpu::Gpu,project::*};
pub fn run()->Result<(),String>{
 let gpu=Gpu::new()?;println!("{}",gpu.name);
 let dir=std::path::Path::new("test-output");std::fs::create_dir_all(dir).unwrap();
 for k in 0..6{
  let p=Project::preset(k);let start=std::time::Instant::now();
  for i in 0..FRAMES{
   let draw=[0,4,9,15,22,34,45,54,59].contains(&i);
   let bytes=gpu.frame(&p,i,if draw{512}else{0})?;
   if draw{
    let mut enc=png::Encoder::new(std::fs::File::create(dir.join(format!("p{k}-{i}.png"))).unwrap(),512,512);
    enc.set_color(png::ColorType::Rgba);enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&bytes).unwrap();
   }
  }println!("{} {:?}",k,start.elapsed());
 }
 Ok(())
}
