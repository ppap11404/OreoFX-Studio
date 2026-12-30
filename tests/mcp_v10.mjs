// SPDX-License-Identifier: GPL-3.0-only
// Workbench 10.1.0, public AI interface 5.1. Uses the official SDK client
// opened by mcp.mjs and an isolated workspace. Never launches a game.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import {inflateSync} from 'node:zlib';
import {execFileSync, spawnSync} from 'node:child_process';

const readTools = [
  'scene_pass','field_info','field_probe','field_slice','simulation_graph_get','module_compile',
  'particle_inspect','particle_trace','event_trace','performance_profile','simulation_validate',
  'simulation_compare','render_passes','collision_probe','weapon_inspect',
  'battlefx_plan','battlefx_check','battlefx_frame',
];
const writeTools = [
  'scene_object','fluid_settings','field_write','field_bake','simulation_graph_set','simulation_patch',
  'behavior_save','module_load','material_set','fracture_mesh','sprite_optimize','weapon_create','weapon_export',
  'battlefx_bake',
];
const templates = ['armor','chrono','collapse','mushroom','naval','salvo','tesla','twin','weapon'];
const close = (a,b,eps=0.0001) => assert(Number.isFinite(a) && Math.abs(a-b)<eps, a+' differs from '+b);
const readJSON = (root,file) => JSON.parse(fs.readFileSync(path.join(root,file),'utf8'));
const inspect = call => call('project_get',{compact:true});
const summary = call => call('simulation_graph_get',{compact:true});
const wind = {channel:'wind',shape:'uniform',value:[0.5,0.2,0.1],grid:8};

const system = {
  backend:'cpu',seed:1701,
  attributes:{heat:900,temp:[0,0,0],wet:false},
  parameters:{drag:0.95},
  modules:{
    cool:[{op:'mul',target:'heat',value:'system.drag'}],
    apply:[{op:'call',module:'cool'},{op:'set',target:'color.a',value:'1-t'}],
    unused:[{op:'add',target:'angle.x',value:0.1}],
  },
  emitters:[
    {name:'pellet',life:9,count:4,position:[0,0.4,0],shape:'ring',radius:0.14,
     velocity:[0,-0.1,0],size:0.024,collide:true,trail:4,
     update:[{op:'call',module:'apply'},{op:'sample',channel:'wind',target:'temp'}],
     collision:[{op:'set',target:'wet',value:'water'},{op:'emit',event:'steam',when:'hits==1 && wet'}],
     renderers:[{kind:'sprite'},{kind:'ribbon'}]},
    {name:'hiss',on:'steam',source:'pellet',count:2,life:5,speed:0.05,spread:18,
     inherit_attributes:true,renderers:[{kind:'sprite'}]},
  ],
  colliders:[{shape:'water',center:[0,0,0],material:19}],
};

async function rejected(call,name,args,pattern){
  const before=await inspect(call);
  const message=await call(name,args,true);
  if(pattern)assert.match(message,pattern,name);
  assert.deepEqual(await inspect(call),before,name+' mutated a rejected transaction');
}

async function previewEdit(call,name,args){
  const before=await inspect(call);
  const result=await call(name,{...args,dry_run:true,if_revision:before.revision});
  assert.deepEqual(await inspect(call),before,name+' committed a dry run');
  return result;
}

// Decode a PNG independently. Verify the actual attached pixels, dimensions
// and ID bytes without depending on the renderer or an image package.
function pixels(root,file,width){
  const png=fs.readFileSync(path.join(root,file));
  assert.equal(png.subarray(0,8).toString('hex'),'89504e470d0a1a0a',file);
  assert.equal(png.readUInt32BE(16),width,file);
  assert.equal(png.readUInt32BE(20),width,file);
  assert.deepEqual([...png.subarray(24,29)],[8,6,0,0,0],file);
  const chunks=[];
  for(let at=8;at<png.length;){
    const n=png.readUInt32BE(at);
    assert(at+n+12<=png.length,file);
    if(png.toString('ascii',at+4,at+8)==='IDAT')chunks.push(png.subarray(at+8,at+8+n));
    at+=12+n;
  }
  const stride=4*width;
  const raw=inflateSync(Buffer.concat(chunks),{maxOutputLength:width*(stride+1)});
  assert.equal(raw.length,width*(stride+1));
  const rgba=Buffer.alloc(width*stride);
  let visible=0;
  for(let y=0,i=0,k=0;y<width;y++){
    const filter=raw[k++];
    assert(filter<=4);
    for(let x=0;x<stride;x++,i++){
      const a=x>=4?rgba[i-4]:0, b=y?rgba[i-stride]:0, c=x>=4&&y?rgba[i-stride-4]:0;
      const p=a+b-c, da=Math.abs(p-a), db=Math.abs(p-b), dc=Math.abs(p-c);
      const near=da<=db&&da<=dc?a:db<=dc?b:c;
      rgba[i]=(raw[k++]+[0,a,b,(a+b)>>1,near][filter])&255;
      if(x%4===3&&rgba[i]) visible++;
    }
  }
  return {rgba,visible};
}

function checkCatalog(tools){
  const map=new Map(tools.map(t=>[t.name,t]));
  for(const name of [...readTools,...writeTools]){
    const t=map.get(name);
    assert(t,name);
    assert.equal(t.annotations.readOnlyHint,readTools.includes(name),name);
    const props=t.inputSchema.properties;
    assert.equal(Object.hasOwn(props,'if_revision'),writeTools.includes(name),name);
    if(writeTools.includes(name)&&!['behavior_save','weapon_export','battlefx_bake'].includes(name)){
      assert.equal(props.dry_run?.type,'boolean',name+' missing dry_run');
    }
  }
  for(const [name,keys] of Object.entries({
    simulation_compare:['other'],particle_trace:['id'],material_set:['emitter'],
    field_bake:['source'],scene_pass:['pass'],scene_object:['id'],weapon_export:['path'],
  }))assert.deepEqual(map.get(name).inputSchema.required,keys,name);
}

async function graphTests({call,root}){
  await call('project_create',{preset:0});
  await call('timeline_set',{size:256,frames:24,first:0,last:23});
  await call('simulation_set',{grid:128});
  const info=await call('effect_info',{min_interface:'5.1'});
  for(const key of ['programmable_simulation','particle_events','gpu_particles','field_channels',
    'materials','fracture','scene_objects','weapon_pipeline'])assert(info.features.includes(key),key);
  const caps=await call('simulation_graph_get',{compact:true,vocabulary:true});
  assert.equal(caps.system,null);
  assert.deepEqual(caps.weapon_templates.slice().sort(),templates);
  assert.equal(caps.materials.length,10);
  assert(caps.vocabulary.ops.force&&caps.vocabulary.ops.sample);
  assert.equal(caps.vocabulary.limits.bytecode_per_stage,512);
  assert.equal(caps.vocabulary.limits.trail,128);
  const before=await inspect(call);
  const plan=await call('module_compile',{system,sample:5});
  assert(plan.valid&&plan.instructions>0&&plan.sample.live===12);
  assert.deepEqual(plan.events,['steam']);
  assert.deepEqual(plan.attributes,{heat:'float',wet:'bool',temp:'vec3'});
  assert.deepEqual(plan.emitters[0].fields,['wind']);
  assert.deepEqual(await inspect(call),before);
  await rejected(call,'module_compile',{system,sample:24},/outside/i);
  await rejected(call,'module_compile',{system,modules:{apply:[{op:'call',module:'apply'}]}},/recursive/i);
  await rejected(call,'simulation_graph_set',{system,clear:true});
  await rejected(call,'simulation_graph_set',{system:{emitters:[{name:'bad',marker:'socket:missing'}]}});
  await rejected(call,'simulation_graph_set',{system:{emitters:[{name:'bad',spawn:[{op:'set',target:'size',value:'vec2(1,2)'}]}]}});
  const edit={system,particles_only:true};
  assert((await previewEdit(call,'simulation_graph_set',edit)).compiled.valid);
  const applied=await call('simulation_graph_set',{...edit,if_revision:before.revision});
  assert.equal(applied.change_number,before.change_number+1);
  assert.deepEqual((await inspect(call)).project.simulation,applied.graph);
  assert.deepEqual(await summary(call),applied.graph);
  await rejected(call,'simulation_patch',{if_revision:before.revision,values:{seed:99}});
  await rejected(call,'simulation_patch',{emitter:'pellet',remove:true},/source/i);
  await rejected(call,'simulation_patch',{emitter:'hiss',add:true,values:{}});
  await rejected(call,'simulation_patch',{emitter:'hiss',values:{spred:9}});
  await call('simulation_patch',{emitter:'extra',add:true,values:{life:12}});
  assert.equal((await summary(call)).emitters.length,3);
  await call('simulation_patch',{emitter:'extra',remove:true});
  assert.deepEqual(await summary(call),applied.graph);
  const saved=await call('behavior_save',{path:'spark-logic.json',names:['apply']});
  assert.deepEqual(saved.names,['apply','cool']);
  assert.equal(saved.bytes,fs.statSync(path.join(root,saved.path)).size);
  const lib=readJSON(root,saved.path);
  assert.equal(lib.schema,'oreo.behaviors/1');
  assert.deepEqual(Object.keys(lib.modules).sort(),saved.names);
  await rejected(call,'behavior_save',{path:saved.path});
  await rejected(call,'module_load',{preset:'cooling'},/conflict/i);
  await rejected(call,'module_load',{preset:'spin',path:saved.path});
  await call('simulation_graph_set',{clear:true});
  assert.equal((await summary(call)).system,null);
  await call('module_load',{path:saved.path});
  assert.deepEqual((await summary(call)).modules,saved.names);
  await call('module_load',{preset:'spin'});
  assert((await summary(call)).modules.includes('spin'));
  await call('simulation_graph_set',edit);
  console.log('Compiler, dependencies, typed events, revision checks and library PASS');
}


async function fieldTests({call,root}){
  const orig=await call('field_info');
  assert.equal(orig.count,0);
  assert(orig.gas.includes('temperature')&&orig.liquid.includes('foam'));
  assert.deepEqual(orig.capacity.grid,[4,64]);
  await previewEdit(call,'fluid_settings',{profile:'burst'});
  await rejected(call,'fluid_settings',{profile:'mist',values:{adaptive_steps:0}});
  const mist=await call('fluid_settings',{profile:'mist',values:{adaptive_steps:2}});
  assert.equal(mist.fluid.adaptive_steps,2);
  assert.equal((await call('field_info')).fluid.material,mist.fluid.material);
  await previewEdit(call,'field_write',wind);
  assert.equal((await call('field_info')).count,0);
  const wrote=await call('field_write',wind);
  assert.equal(wrote.channels.wind.components,3);
  assert.equal((await inspect(call)).project.has_channels,true);
  await call('field_write',{channel:'bias',shape:'uniform',grid:8,
    keys:[{frame:0,value:[0]},{frame:4,value:[3]}]});
  const readings=await call('field_probe',{source:'bank',channels:['wind','bias'],frame:2,
    points:[0,0,0, 0.2,0,0]});
  assert.equal(readings.samples.length,2);
  for(const {values} of readings.samples){
    close(values.bias,1.5);
    values.wind.forEach((v,i)=>close(v,wind.value[i]));
  }
  const slice=await call('field_slice',{source:'bank',channel:'wind',axis:'z',size:64},false,'sdk-field');
  close(slice.max,Math.hypot(...wind.value));
  assert.equal(pixels(root,'sdk-field.png',64).visible,64*64);
  await rejected(call,'field_write',{...wind,grid:65});
  await rejected(call,'field_write',{...wind,injection:'temperature'});
  await rejected(call,'field_write',{...wind,keys:[{frame:0},{frame:0}]});
  await rejected(call,'field_probe',{source:'bank',channel:'wind',point:[0,0,0],points:[0,0,0]});
  await rejected(call,'field_slice',{source:'bank',channel:'wind',axis:'w',size:64});
  const bake={source:'particles',emitter:'pellet',channels:['heat','flow'],
    attributes:{heat:'heat',flow:'velocity'},grid:8,first:0,last:6,step:2,inject:false};
  await rejected(call,'field_bake',{...bake,attributes:{heat:'mistyped'}});
  const plan=await previewEdit(call,'field_bake',bake);
  assert.equal(plan.channels.heat.key_count,4);
  const final=await call('field_bake',bake);
  assert.deepEqual(Object.keys(final.channels).sort(),['bias','flow','heat','wind']);
  assert.equal(final.channels.flow.components,3);
  assert.equal(final.channels.heat.components,1);
  assert.equal(final.channels.heat.source,'particles');
  assert(final.channels.heat.peak>0);
  assert.equal(final.channels.heat.stale,false);
  const direct={frame:2,channels:['heat','flow'],point:[0,0.2,0]};
  const snapshot=async opts=>(await call('field_probe',{...direct,...opts})).samples[0].values;
  const bank=await snapshot({source:'bank'});
  const live=await snapshot({source:'particles',grid:8,emitter:'pellet',attributes:bake.attributes});
  assert(bank.heat>0);
  close(bank.heat,live.heat,0.08);
  bank.flow.forEach((x,i)=>close(x,live.flow[i]));
  await call('simulation_patch',{emitter:'pellet',values:{count:5}});
  assert((await call('field_info')).channels.heat.stale);
  await call('undo');
  assert.equal((await call('field_info')).channels.heat.stale,false);
  await call('field_write',{clear:true,channel:'bias'});
  assert.equal((await call('field_info')).count,3);
  console.log('Field interpolation, invalid edits, particle bake and stale tracking PASS');
}

async function particleTests({call}){
  const interval={first:0,last:11};
  const hit=await call('collision_probe',{point:[0,0.5,0],to:[0,-0.5,0],frame:4,radius:0.024});
  close(hit.distance,0.5);
  assert(hit.hit.water);
  assert.equal(hit.hit.material,19);
  assert.deepEqual(hit.hit.normal,[0,1,0]);
  close(hit.hit.t,0.476);
  await rejected(call,'collision_probe',{point:[0,0,0],to:[1,0,0],radius:-1});
  const steam=await call('event_trace',{...interval,event:'steam',limit:2,offset:1});
  assert.equal(steam.total,4);
  assert.equal(steam.truncated,true);
  assert.deepEqual(steam.events.map(e=>e.id),[2,3]);
  for(const e of steam.events){
    assert.equal(e.frame,4);
    assert(e.water&&e.attributes.wet&&e.material===19);
    close(e.attributes.heat,900*(0.95**4),0.001);
    e.attributes.temp.forEach((v,i)=>close(v,wind.value[i]));
  }
  const trace=await call('particle_trace',{...interval,id:1});
  assert.deepEqual(trace.trace.map(x=>x.age),[0,1,2,3,4,5,6,7,8]);
  assert.equal(trace.death.frame,9);
  assert(trace.trace[4].events.includes('steam'));
  assert(trace.trace[4].velocity[1]>0&&trace.trace[4].event_velocity[1]<0);
  const births=await call('event_trace',{frame:4,event:'birth',id:1});
  assert.deepEqual(births.events.map(x=>x.id),[5,6]);
  const getChild=async()=>call('particle_inspect',{frame:4,emitter:'hiss',limit:1});
  const first=await getChild();
  assert.equal(first.total,8);
  const child=first.particles[0];
  assert.equal(child.parent,1);
  assert.equal(child.depth,1);
  assert.deepEqual(child.attributes,trace.trace[4].attributes);
  const report=await call('simulation_validate',interval);
  assert(report.valid);
  assert.equal(report.sampled_peak_live,12);
  assert.equal(report.sampled_births,12);
  assert.equal(report.sampled_budget_drops,0);
  assert.equal(report.sampled_depth_limited,0);
  await rejected(call,'particle_trace',{...interval,id:1,step:0});
  await rejected(call,'particle_inspect',{limit:2049});
  await rejected(call,'particle_inspect',{frame:24});
  await rejected(call,'event_trace',{first:5,last:4});
  await rejected(call,'performance_profile',{step:-1});
  await rejected(call,'simulation_compare',{other:system,tolerance:-1});
  const same=await call('simulation_compare',{...interval,other:{...system,backend:'gpu'},tolerance:0.0001});
  assert(same.same && same.frames.every(r=>r.delta.different_identity===0&&r.delta.different_events===0));
  const changed=await call('simulation_compare',{...interval,other:{...system,seed:45}});
  assert.equal(changed.same,false);
  const revision=(await inspect(call)).revision;
  await call('simulation_patch',{values:{backend:'gpu'}});
  const profile=await call('performance_profile',interval);
  assert(profile.sampled_dispatches>0&&profile.sampled_gpu_particles>0);
  assert(profile.sampled_gpu_transfer_bytes>0&&profile.sampled_gpu_us>0);
  assert.equal(profile.sampled_cpu_particles,0);
  assert.equal(profile.sampled_fallback_frames,0);
  assert.equal(profile.frames[0].profile.update_backend,'no_update');
  assert.equal(profile.frames[1].profile.update_backend,'gpu');
  assert.equal(profile.frames[4].profile.collisions,4);
  assert.equal((await call('undo')).revision,revision);
  assert.deepEqual((await getChild()).particles,first.particles);
  await call('simulation_patch',{values:{max_particles:4}});
  const over=await call('simulation_validate',{frame:4});
  assert(!over.valid&&over.sampled_budget_drops===8);
  assert(over.issues[0].issues.includes('particle_budget'));
  await call('undo');
  console.log('Impact payloads, particle lineage, budgets and CPU/GPU parity PASS');
}

export async function runV10(ctx) {
  checkCatalog(ctx.writableCatalog);
  await graphTests(ctx);
  await fieldTests(ctx);
  await particleTests(ctx);
  await materialTests(ctx);
  await sceneTests(ctx);
  await weaponTests(ctx);
  await rollbackTests(ctx);
  await battleFXTests(ctx);
  for(const name of [...readTools,...writeTools])assert(ctx.invoked.has(name),name+' untested');
}

async function battleFXTests({call,emit,root}){
  const before=await inspect(call);
  const pathName='forge-sdk';
  const options={
    project:'sdk-particles.json',effect:'Primer',first:2,last:9,impact:4,
    binding:{event:'start',cell:[48,48]},anchor:[100,131],
    budgets:{low:{frames:4,impact_frames:1,edge:80}}
  };
  const plan=await call('battlefx_plan',options);
  assert.equal(plan.format,'oreo.fx/1');
  assert.deepEqual(plan.layers[0].anchor,options.anchor);
  assert.equal(plan.layers[0].first,2);
  assert.equal(plan.layers[0].count,8);
  await rejected(call,'battlefx_bake',{...options,path:pathName,if_revision:'stale'},/stale/i);
  await rejected(call,'battlefx_bake',{...options,path:'../outside'});
  await rejected(call,'battlefx_plan',{layers:[{directory:'../outside'}]});
  await rejected(call,'battlefx_plan',{layers:[{directory:'.',ignored:1}]});
  assert(!fs.existsSync(path.join(root,pathName)));
  const baked=await emit('battlefx_bake',{...options,path:pathName,if_revision:before.revision});
  assert.equal(baked.verified,true);
  assert.equal(baked.state,'completed');
  for(const tier of ['low','medium','high']){
    const book=readJSON(root,pathName+'/'+tier+'/BattleFX.json');
    assert.equal(book.effects.Primer.duration,baked.clock.duration);
    assert.equal(book.bindings[0].event,'start');
    assert.equal(book.materials.B_Studio_00.shader,'Baked.fx.wgsl');
    assert(baked.tiers[tier].pixels<=plan.tiers[tier].pixels);
  }
  assert.equal((await call('battlefx_check',{path:pathName,verify_sources:true})).sources_checked,8);
  const preview=await call('battlefx_frame',{path:pathName,tier:'high',frame:3.5,width:160},false,'forge-interpolated');
  assert.equal(preview.source,'atlas_preview');
  assert.deepEqual(preview.samples[0].source,[3,4]);
  await rejected(call,'battlefx_bake',{...options,path:pathName},/exists/i);
  await rejected(call,'battlefx_frame',{path:pathName,frame:10});
  await rejected(call,'battlefx_plan',{...options,detail:{rate:5}});
  await rejected(call,'battlefx_plan',{...options,detail:{layers:['Unknown']}});
  const detailPlan={
    layers:[{directory:pathName+'/Frames',name:'Impact',prefix:'FX_'}],
    effect:'Detail', tiers:['high','medium'],detail:{layers:['Impact'],rate:2,mode:'all_frames'},
    budgets:{high:{edge:48,frames:5,impact_frames:1}},impact:2
  };
  assert.deepEqual((await call('battlefx_plan',detailPlan)).detail.layers,['Impact']);
  const hd=await emit('battlefx_bake',{...detailPlan,path:'forge-detail'});
  assert.equal(hd.verified,true);
  assert(hd.tiers.high.detail.pages>=1 && hd.tiers.high.detail.pixels<=96*1024*1024);
  assert.equal(hd.tiers.high.detail.budget.mode,'all_frames');
  assert(hd.tiers.high.detail.tiles[0].source_frames>=hd.sources[0].visible_frames);
  assert(!hd.tiers.medium.detail);
  for(const tier of ['high','medium']){
    const book=readJSON(root,'forge-detail/'+tier+'/BattleFX.json');
    const first=Object.values(book.materials)[0];
    if(tier==='high'){
      assert.equal(first.detail.rate,2);
      assert(first.detail.pages.length>0);
    }else assert(!first.detail);
  }
  const args={path:'forge-detail',tier:'high',frame:3.5,width:160};
  const enhanced=await call('battlefx_frame',args,false,'forge-detail');
  const base=await call('battlefx_frame',{...args,detail:false},false,'forge-fallback');
  assert.equal(enhanced.samples[0].detail,true);
  assert(!base.samples[0].detail);
  assert.deepEqual(enhanced.anchor,base.anchor);
  assert.equal((await call('battlefx_check',{path:'forge-detail',verify_sources:true})).sources_checked,8);
  assert.deepEqual(await inspect(call),before);
  console.log('BattleFX native bake, RGBA reimport, detail pages and fallback PASS');
}

async function materialTests({call,root}){
  await call('project_save',{path:'sdk-particles.json'});
  const get=()=>call('simulation_graph_get',{emitter:'pellet'});
  const passOutputs=new Set();
  for(const pass of ['particles','alpha','depth','normals','emission','velocity','id']){
    const meta=await call('render_passes',{pass,frame:3,width:96},false,'sdk-'+pass);
    assert.equal(meta.pass,pass);
    assert.equal(meta.source,'programmable_particles');
    const {visible,rgba}=pixels(root,'sdk-'+pass+'.png',96);
    assert(visible>0&&visible<96*96,pass);
    passOutputs.add(rgba.toString('base64'));
  }
  assert(passOutputs.size>=5);
  await rejected(call,'render_passes',{pass:'incorrect'});
  await rejected(call,'render_passes',{width:2048});
  const slot={emitter:'pellet',index:0};
  for(const bad of [
    {index:18},{preset:'bad'},{material:{typo:true}},{material:{roughness:1.2}},
    {material:{temperature_attr:'missing'}},{material:{opacity_attr:'temp'}},
    {texture:'../missing.png'},{add:true,remove:true},{remove:true,preset:'glass'},
  ])await rejected(call,'material_set',{...slot,...bad});
  const config={...slot,preset:'ember',texture:'sdk-particles.png',mask:'sdk-alpha.png',
    normal_map:'sdk-normals.png',material:{temperature_attr:'heat',roughness:0.6}};
  await previewEdit(call,'material_set',config);
  assert.deepEqual((await get()).omitted_assets,[]);
  await call('material_set',config);
  const result=await get();
  const mat=result.system.emitters[0].renderers[0].material;
  assert.equal(mat.temperature_attr,'heat');
  close(mat.roughness,0.6);
  assert.equal(result.use_patch_to_preserve_assets,true);
  assert(!JSON.stringify(result).includes('rgba_z'));
  assert.deepEqual(result.omitted_assets.map(t=>t.map).sort(),['mask','normal_map','texture']);
  assert(result.omitted_assets.every(t=>t.frames===1&&t.width===96&&t.height===96));
  await call('material_set',{emitter:'pellet',add:true,kind:'light',preset:'energy'});
  assert.deepEqual((await summary(call)).emitters[0].renderers,['sprite','ribbon','light']);
  await call('material_set',{emitter:'pellet',index:2,remove:true});
  await call('simulation_patch',{emitter:'pellet',values:{size:0.03}});
  assert.deepEqual((await get()).omitted_assets,result.omitted_assets);
  const light=async()=>(await call('parameter_list',{names:['shading.sun']}))['shading.sun'].value;
  const sun=await light(), timeline=(await inspect(call)).project;
  const tune={pixels:90,indexed:true,strength:0.7};
  const plan=await previewEdit(call,'sprite_optimize',tune);
  assert.equal(plan.suggested_diffusion,30);
  assert(plan.tuned_renderers===3&&plan.min_radius>0);
  const optimized=await call('sprite_optimize',tune);
  assert.deepEqual(plan.finish,optimized.finish);
  assert.equal((await inspect(call)).project.frames,timeline.frames);
  assert.equal(await light(),sun);
  await rejected(call,'sprite_optimize',{pixels:1});
  console.log('Seven pass PNGs, material attributes and texture retention PASS');
}

async function sceneTests({call,root}){
  const arm={id:'arm',path:'travel.glb',role:'model',
    keys:{0:{translation:[0,0,0]},4:{translation:[0,0.1,0]}}};
  await previewEdit(call,'scene_object',arm);
  await call('scene_object',arm);
  await call('scene_object',{id:'tip',copy:'arm',parent:'arm/node:0'});
  await rejected(call,'scene_object',{id:'arm',parent:'tip/node:0'});
  await rejected(call,'scene_object',{id:'arm',remove:true});
  const pose=await call('stage_info',{frame:2});
  assert.equal(pose.objects.tip.parent,'arm/node:0');
  assert.notEqual(pose.object_ids.arm,pose.object_ids.tip);
  close(pose.pose.markers['arm/model'].fx[1],0.1);
  const trace={emitter:'attached',add:true,values:{marker:'arm/node:0',follow:true,life:7}};
  await call('simulation_patch',trace);
  const marker=pose.pose.markers['arm/node:0'].fx;
  const attached=(await call('particle_inspect',{frame:2,emitter:'attached'})).particles[0];
  marker.forEach((v,i)=>close(attached.position[i],v));
  await call('simulation_patch',{emitter:'attached',remove:true});
  const probe={x:48,y:48};
  for(const pass of ['depth','normals','id','mask','models','albedo','emission','roughness','team','ao']){
    const response=await call('scene_pass',{frame:1,width:96,pass,probes:[probe]},false,'sdk-object-'+pass);
    assert.equal(response.pass,pass);
    assert.deepEqual(response.object_ids,pose.object_ids);
    const {rgba}=pixels(root,'sdk-object-'+pass+'.png',96);
    const i=4*(96*probe.y+probe.x);
    assert.deepEqual([...rgba.subarray(i,i+4)],response.probes[0].rgba,pass+' probe mismatch');
    if(pass==='id'){
      const n=rgba.readUIntLE(i,3);
      assert(Object.values(pose.object_ids).includes(n));
    }
  }
  await rejected(call,'scene_pass',{pass:'bad'});
  // Give the read-only server one self-contained fixture for all domains.
  await call('asset_import',{path:'travel.glb',role:'model'});
  const liquid=await call('layer_add',{kind:'splash',strip:{enabled:false}});
  assert.equal(liquid.id,1);
  const saved=await inspect(call);
  await call('project_save',{path:'sdk10.json'});
  const options={name:'shard',parts:6,material:'glass',start:3,seed:9,secondary:false,smoke:false};
  const dry=await previewEdit(call,'fracture_mesh',{options});
  const cut=await call('fracture_mesh',{options});
  assert.deepEqual(cut.timeline,dry.timeline);
  assert.equal(cut.parts,6);
  assert.equal(cut.material,'glass');
  assert(cut.triangles>0&&cut.connections>0);
  assert.equal(cut.timeline.reduce((n,item)=>n+item.count,0),6);
  for(const item of cut.timeline){
    const entry=await call('simulation_graph_get',{emitter:item.emitter});
    assert(entry.use_patch_to_preserve_assets);
    assert.equal(entry.omitted_assets[0].parts,item.count);
  }
  await rejected(call,'fracture_mesh',{options:{parts:0}});
  await call('project_open',{path:'sdk10.json'});
  assert.equal((await inspect(call)).revision,saved.revision);
  assert.equal((await call('simulation_graph_get',{emitter:'pellet'})).omitted_assets.length,3);
  console.log('Moving GLB hierarchy, ten independently checked scene passes and fracture PASS');
}


async function weaponTests({call,emit,root}){
  await rejected(call,'weapon_create',{family:'unknown'});
  await rejected(call,'weapon_create',{family:'twin',energy:-1});
  for(const family of templates){
    const options={family,grid:128,size:256,seed:1701};
    const planned=await previewEdit(call,'weapon_create',options);
    const built=await call('weapon_create',options);
    assert.equal(built.family,family);
    assert.deepEqual(planned.graph,built.graph);
    assert.equal(built.seed,1701);
    const doc=await call('weapon_inspect');
    assert.deepEqual(doc.graph,built.graph);
    const names=doc.graph.emitters.map(e=>e.name);
    assert.deepEqual(doc.dependencies.map(x=>x.name),names);
    assert.deepEqual(Object.keys(doc.components).sort(),built.components.slice().sort());
    assert.equal(doc.project_last,built.frames-1);
    const groups=Object.entries(doc.components);
    const indices=groups.flatMap(([,ids])=>ids);
    assert.equal(new Set(indices).size,indices.length);
    for(const [key,ids] of groups){
      if(key==='layers')assert.equal(ids.length,0);
      for(const id of ids) assert.equal(names[id].split('_')[0],key,family);
    }
    assert(indices.length>0);
    const report=await call('simulation_validate',{first:0,last:doc.project_last});
    assert(report.valid&&report.sampled_peak_live>0,family);
  }
  const twin=await call('weapon_create',{family:'twin',grid:128,size:256,seed:173});
  const rev=(await inspect(call)).revision;
  await rejected(call,'project_patch',{operations:[
    {name:'layer_add',arguments:{kind:'smoke'},as:'mist'},
    {name:'weapon_create',arguments:{family:'naval'}},
    {name:'layer_update',arguments:{id:'$mist',strip:{enabled:false}}},
  ]},/unknown layer alias/i);
  await rejected(call,'timeline_set',{frames:21,stretch:true},/帧率/);
  assert.equal((await inspect(call)).revision,rev);
  const particles=()=>call('particle_inspect',{frame:11,limit:128});
  const initial=(await particles()).particles;
  assert(initial.length>0);
  await call('variant_apply',{seed:18541});
  assert.notDeepEqual((await particles()).particles,initial);
  await call('undo');
  assert.deepEqual((await particles()).particles,initial);
  const groups=(await call('weapon_inspect')).components;
  assert.equal(groups.flash.length,2);
  assert.equal(groups.fire.length,2);
  const opts={size:256,first:3,last:5,components:['flash','fire'],format:'sequence',path:'ten-short'};
  await rejected(call,'weapon_export',{...opts,components:['flash','flash']});
  await rejected(call,'weapon_export',{...opts,components:['missing']});
  await rejected(call,'weapon_export',{...opts,last:twin.frames});
  assert(!fs.existsSync(path.join(root,opts.path)));
  const part=await emit('weapon_export',opts);
  assert.equal(part.frames,6);
  assert.equal(part.progress,1);
  const manifest=readJSON(root,'ten-short/manifest.json');
  assert.deepEqual(manifest,part.result);
  assert.equal(manifest.schema,'oreo.weapon/1');
  assert.deepEqual([manifest.first,manifest.last,manifest.size,manifest.faces],[3,5,256,1]);
  assert.deepEqual(manifest.components.map(c=>c.name),opts.components);
  for(const entry of manifest.components){
    assert.deepEqual(entry.indices,groups[entry.name]);
    assert.equal(fs.readdirSync(path.join(root,opts.path,entry.path)).filter(f=>f.endsWith('.png')).length,3);
  }
  await rejected(call,'weapon_export',opts);
  const broader=await emit('weapon_export',{...opts,path:'ten-long',first:0,last:12});
  assert.equal(broader.frames,26);
  // Re-rendering an interval must not move project fade keys to the cut.
  for(const entry of manifest.components){
    let visible=0;
    for(let t=3;t<=5;t++){
      const short=pixels(root,'ten-short/'+entry.path+'/FX_00'+(t-3)+'.png',256);
      const full=pixels(root,'ten-long/'+entry.path+'/FX_00'+t+'.png',256);
      assert(short.rgba.equals(full.rgba),entry.name+' cut differs at frame '+t);
      visible+=short.visible;
    }
    assert(visible>0,entry.name+' exported blank');
  }
  await call('project_open',{path:'ten-short/project.json'});
  assert.deepEqual((await call('weapon_inspect')).components,groups);
  assert.equal((await inspect(call)).project.last,twin.frames-1);

  // A child-only export must still get events from its hidden parent.
  await call('project_create',{preset:0});
  await call('simulation_graph_set',{system,particles_only:true});
  const child=await emit('weapon_export',{...opts,path:'ten-child',components:['hiss'],first:4,last:5});
  assert(pixels(root,'ten-child/'+child.result.components[0].path+'/FX_000.png',256).visible>0);
  console.log('Nine weapon families, independent exports, preserved fades and hidden source events PASS');
}

async function rollbackTests({call}){
  const base=await inspect(call);
  const snap=await call('project_snapshot',{label:'Before grouped changes'});
  assert.equal(base.revision,snap.revision);
  const operations=[
    {name:'simulation_patch',arguments:{emitter:'pellet',values:{speed:0.1}}},
    {name:'field_write',arguments:wind},
    {name:'material_set',arguments:{emitter:'pellet',preset:'glass'}},
  ];
  const bad={name:'material_set',arguments:{emitter:'hiss',material:{opacity_attr:'unknown'}}};
  await rejected(call,'project_patch',{operations:[...operations,bad]});
  assert.equal((await call('field_info')).count,0);
  const draft=await previewEdit(call,'project_patch',{operations});
  assert(draft.diff.total>2);
  for(const key of ['/channels','/simulation/emitters/0/speed','/simulation/emitters/0/renderers/0/material/blend']){
    assert(draft.diff.changes.some(c=>c.path===key),'missing change '+key);
  }
  const edit=await call('project_patch',{operations,if_revision:snap.revision});
  assert.deepEqual(edit.diff,draft.diff);
  assert.deepEqual(await call('project_diff',{from:snap.path}),edit.diff);
  assert.equal(edit.change_number,base.change_number+1);
  await rejected(call,'project_restore',{id:snap.id,group:'simulation',if_revision:base.revision});
  assert.equal((await call('undo')).revision,snap.revision);
  assert.equal((await call('redo')).revision,edit.revision);
  const group={id:snap.id,group:'simulation'};
  const expect=await previewEdit(call,'project_restore',group);
  assert(expect.diff.changes.every(c=>c.path.startsWith('/simulation')));
  const partial=await call('project_restore',group);
  assert.deepEqual(partial.diff,expect.diff);
  assert.equal((await call('field_info')).count,1);
  const restored=await call('simulation_graph_get',{emitter:'pellet'});
  assert.equal(restored.system.emitters[0].speed,0);
  assert.equal(restored.system.emitters[0].renderers[0].material.blend,'over');
  const channels=await call('project_restore',{id:snap.id,group:'channels',if_revision:partial.revision});
  assert.equal(channels.revision,snap.revision);
  assert.equal((await call('field_info')).count,0);
  console.log('Atomic rollback, dry-run diffs, undo and grouped checkpoint restore PASS');
}


export async function runReadOnly({call,root,names,writableCatalog,focused}){
  const canSave=['analyze_quality','reference_profile','export_validate','scene_preview'];
  const expected=writableCatalog.filter(t=>t.annotations.readOnlyHint||canSave.includes(t.name)).map(t=>t.name);
  assert.deepEqual(names.slice().sort(),expected.sort());
  const before=await inspect(call);
  assert(before.project.simulation&&before.project.has_channels);
  assert(!JSON.stringify(before).includes('rgba_z'));
  // Exercise all disabled routes, including rejected, invalid game requests.
  // Even a malformed write must be refused before the write handler runs.
  let refused=0;
  for(const t of writableCatalog){
    if(names.includes(t.name))continue;
    const options=t.name.startsWith('effect_game_') ? {path:'../missing.png',out:'../invalid'} : {};
    assert.match(await call(t.name,options,true),/read.only session/i,t.name);
    refused++;
  }
  assert.equal(refused,99);
  for(const name of canSave)assert.match(await call(name,{out:'forbidden.json'},true),/read.only/i);
  assert(!fs.existsSync(path.join(root,'forbidden.json')));
  const cases={
    project_get:{compact:true},preset_list:{},parameter_list:{names:['zoom']},
    preview_frame:{frame:2,width:96},preview_sheet:{frames:[1,4],width:96},
    preview_directions:{frame:4,width:96,directions:8},analyze_animation:{last:6,width:96},
    compare_reference:{frame:2,path:'sdk-particles.png',width:96},
    render_status:{},workspace_list:{},session_info:{},
    reference_analyze:{path:'sdk-particles.png'},reference_compare:{path:'sdk-particles.png',frame:2,width:96},
    layer_list:{},layer_get:{id:1},preview_variants:{frame:2,width:96},
    project_history:{count:1},project_diff:{from:'sdk10.json'},
    module_search:{tags:['wave']},module_get:{id:'vapor7'},module_preview:{ids:['vapor7'],width:80,columns:1},
    experience_search:{scope:'test-wave'},preview_animation:{first:0,last:3,step:1,width:96},
    queue_plan:{projects:['sdk10.json']},creative_info:{},
    procedural_check:{script:{version:1,ops:[{op:'curve',parameter:'smoke',from:0,to:4,step:2,percent:'=100*(1-t)'}]}},
    analyze_quality:{frames:[1,2],width:96},reference_profile:{path:'sdk-particles.png'},
    cache_status:{},render_estimate:{first:1,last:4},event_inspect:{},liquid_info:{layer:1,frames:[0,2]},
    effect_info:{min_interface:'5.1'},game_test_info:{},fluid_info:{},stage_info:{frame:2},
    scene_pass:{pass:'normals',frame:2,width:96},motion_library:{},glb_inspect:{frame:2},
    glb_compare:{modes:['lit','normals'],width:128},field_info:{},
    field_probe:{source:'bank',channel:'wind',frame:2,point:[0,0,0]},
    field_slice:{source:'bank',channel:'wind',size:64},simulation_graph_get:{compact:true},
    module_compile:{sample:4},particle_inspect:{frame:3,limit:1},particle_trace:{id:1,last:7},
    event_trace:{event:'steam',last:8},performance_profile:{last:7},simulation_validate:{last:7},
    simulation_compare:{other:system,last:7},render_passes:{frame:2,width:96,pass:'particles'},
    collision_probe:{point:[0,0.4,0]},weapon_inspect:{},light_info:{},effect_phases:{samples:8,width:96},
    style_catalog:{},
    battlefx_plan:{project:'sdk-particles.json'},
    battlefx_check:{path:'forge-sdk',verify_sources:true},
    battlefx_frame:{path:'forge-sdk',tier:'medium',frame:4,width:128},
  };
  if(!focused){
    const gallery={path:'v3-variants'};
    const ids=(await call('review_get',{...gallery,image:false})).ranking.slice(0,2);
    Object.assign(cases,{
      effect_review:{path:'water-choice',ids:['v001'],image:false},
      review_get:{...gallery,image:false},review_compare:{...gallery,ids},
      queue_status:{path:'v3-queue',verify:true},export_validate:{path:'v3-inline.apng'},
      scene_preview:{path:'v3-inline.apng',frames:[0,1,2],width:192,height:160,backgrounds:['grass']},
      reference_decompose:{path:'v3-inline.apng',features:['timing','bounds']},
      effect_status:{path:'water-final',verify:true},style_distance:{styles:['Whitewater','Foaming'],weights:[0.92,0.08]},
    });
    assert.deepEqual(Object.keys(cases).sort(),names.slice().sort());
  }
  for(const [name,args] of Object.entries(cases)){
    const r=await call(name,args);
    if(name==='module_compile')assert(r.valid&&r.sample.live>0);
    if(name==='project_diff')assert.equal(r.total,0);
    if(name==='simulation_graph_get')assert.deepEqual(r,before.project.simulation);
    if(name==='simulation_validate')assert(r.valid);
    if(name==='event_trace')assert.equal(r.total,4);
    if(name==='game_test_info'){
      assert(r.preflight_only&&!r.available);
      assert(r.read_only||r.reason?.length,'expected read-only status or missing installation reason');
    }
  }
  for(const name of readTools)assert(Object.hasOwn(cases,name));
  assert.deepEqual(await inspect(call),before);
  console.log('Read-only SDK calls',Object.keys(cases).length,'write rejections',refused,'PASS');
}

export async function runConsole({cli,cliOptions,exe,studio,root,writableCatalog}){
  const invoke=(name,args={},...rest)=>cli('--call',name,JSON.stringify(args),'--root',root,...rest);
  const fail=(args,expected)=>{
    const result=spawnSync(exe,args,cliOptions);
    assert.ifError(result.error);
    assert.equal(result.status,1,JSON.stringify(args));
    assert.match(result.stderr,expected);
    assert.equal(result.stdout.trim(),'');
  };
  const full=cli('--tools'), ro=cli('--tools','--read-only');
  assert.equal(ro.length,69);
  assert.deepEqual(full,writableCatalog);
  for(const tool of ro){
    assert(tool.annotations.readOnlyHint);
    assert(!Object.hasOwn(tool.inputSchema.properties,'out'));
  }
  const config=cli('--config','--root',root,'--read-only').mcpServers.oreofx;
  assert.equal(path.resolve(config.command),path.resolve(exe));
  assert.deepEqual(config.args,['--stdio','--root',root,'--read-only']);
  assert.equal(invoke('session_info').tools,168);
  assert.equal(invoke('session_info',{},'--read-only').tools,69);
  assert.equal(invoke('particle_trace',{id:1,last:10},'--project','sdk10.json').death.frame,9);
  const preview=invoke('render_passes',{width:96,pass:'velocity',frame:2},'--project','sdk-particles.json','--out','cli-motion.png');
  assert.equal(preview.image,'cli-motion.png');
  assert(pixels(root,preview.image,96).visible>0);
  const content=invoke('render_passes',{width:96,pass:'velocity',frame:2},'--project','sdk-particles.json','--read-only');
  assert(Buffer.from(content.png_base64,'base64').equals(fs.readFileSync(path.join(root,preview.image))));
  const invalid='must-not-exist.png';
  fail(['--call','render_passes','{}','--project','sdk10.json','--read-only','--out',invalid],/read.only/i);
  fail(['--call','project_save','{"path":"cli.json"}'],/exists/i);
  fail(['--call','particle_inspect','{"frame":999}','--project','sdk10.json'],/outside|interval/i);
  fail(['--call','field_write','{"unknown":7}'],/unknown field/i);
  fail(['--call','simulation_graph_set','{'],/line 1/i);
  fail(['--call','unknown_tool'],/Unknown tool/);
  assert(!fs.existsSync(path.join(root,invalid)));
  const batch=[
    {name:'project_create',arguments:{preset:0}},
    {name:'simulation_graph_set',arguments:{system,particles_only:true}},
    {name:'field_write',arguments:wind},
    {name:'simulation_validate',arguments:{first:0,last:9}},
    {name:'render_passes',arguments:{pass:'id',frame:3,width:96},out:'batch-id.png'},
    {name:'weapon_export',arguments:{path:'batch-weapon',components:['hiss'],first:4,last:6,size:256,format:'sequence'}},
  ];
  const file=(name,steps)=>fs.writeFileSync(path.join(root,name),JSON.stringify(steps),{flag:'wx'});
  file('batch.json',batch);
  const output=cli('--batch','batch.json','--root',root);
  assert.equal(output.length,batch.length);
  assert(output[3].valid);
  assert(pixels(root,output[4].image,96).visible>0);
  assert.equal(output[5].state,'completed');
  assert.equal(output[5].frames,3);
  assert.deepEqual(output[5].result,readJSON(root,'batch-weapon/manifest.json'));
  file('batch-fail.json',[batch[0],{name:'field_write',arguments:{...wind,grid:1000}},
    {name:'project_save',arguments:{path:'after-error.json'}}]);
  fail(['--batch','batch-fail.json','--root',root],/Step 2 \(field_write\)/);
  assert(!fs.existsSync(path.join(root,'after-error.json')));
  const studioTools=JSON.parse(execFileSync(studio,['--tools','--read-only'],cliOptions));
  assert.deepEqual(studioTools,ro);
  console.log('Console catalog, stdio config, inline image bytes, blocking batch export and failure boundaries PASS');
}
