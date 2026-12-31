// SPDX-License-Identifier: GPL-3.0-only
// npm install --prefix test-output/node-client --ignore-scripts @modelcontextprotocol/sdk@1
import {runWorkbench} from './mcp_v6.mjs';
import {runV4} from './mcp_v4.mjs';
import {runV3} from './mcp_v3.mjs';
import {Client} from '../test-output/node-client/node_modules/@modelcontextprotocol/sdk/dist/esm/client/index.js';
import {StdioClientTransport} from '../test-output/node-client/node_modules/@modelcontextprotocol/sdk/dist/esm/client/stdio.js';
import {StreamableHTTPClientTransport} from '../test-output/node-client/node_modules/@modelcontextprotocol/sdk/dist/esm/client/streamableHttp.js';
import {spawn,execFileSync} from 'node:child_process';
import {once} from 'node:events';
import * as fs from 'node:fs';
import assert from 'node:assert/strict';
import path from 'node:path';
const exe=path.resolve(process.argv[2]||'target/release/oreofx-mcp.exe');
const root=fs.mkdtempSync(path.resolve('test-output/ai-'));
const focused=process.argv.includes('--v10-only');
// The official SDK forwards only its default environment allowlist. Keep
// user-configured ABC/VDB paths without copying unrelated client secrets.
const sdkEnv=Object.fromEntries(['OREOFX_BLENDER','OREOFX_VDB_PYTHON']
  .filter(k=>process.env[k]).map(k=>[k,process.env[k]]));
console.log('Workspace',root);
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
for (const name of (focused ? ['travel.glb'] : ['travel.glb','deform.abc','FX_01.png'])) {
  fs.copyFileSync('test-output/'+name,root+'/'+name);
}
fs.copyFileSync('tests/wall.obj',root+'/wall.obj');
let client;
const invoked=new Set();
let writableCatalog;
const request=async (params, timeout=120_000)=>{
  try {
    return await client.callTool(params,undefined,{timeout});
  } catch (cause) {
    throw new Error('MCP transport failure during '+params.name,{cause});
  }
};
const api={callTool:request,listTools:()=>client.listTools(undefined,{timeout:15_000})};
async function connect(transport,readOnly=false){
  client=new Client({name:'OreoFXTests',version:'10.1.0'});
  await client.connect(transport,{timeout:25_000});
  const list=await client.listTools(undefined,{timeout:15_000});
  assert.equal(list.nextCursor,undefined);
  const server=client.getServerVersion();
  assert.equal(server.name,'oreofx-studio');
  assert.equal(server.version,'10.1.0');
  assert(client.getServerCapabilities().tools);
  const tools=list.tools;
  const names=tools.map(t=>t.name);
  assert.equal(names.length,readOnly ? 69 : 168);
  assert.equal(new Set(names).size,names.length,'duplicate MCP tool name');
  for(const {name,description,inputSchema:s,annotations:a} of tools){
    assert(description?.length>10,name);
    assert.equal(s.type,'object',name);
    assert.equal(s.additionalProperties,false,name);
    for(const key of s.required)assert(Object.hasOwn(s.properties,key),name+'.'+key);
    assert.equal(a.openWorldHint,false,name);
    assert.equal(a.destructiveHint,['experience_write','cache_manage','render_cancel'].includes(name),name);
    if(readOnly){
      assert(a.readOnlyHint,name);
      assert(!Object.hasOwn(s.properties,'out'),name);
    }
  }
  if(!readOnly)writableCatalog=tools;
  const info=await call('session_info');
  assert.equal(info.read_only,readOnly);
  assert.equal(info.version,server.version);
  assert.equal(info.ai_interface,'5.1');
  assert.equal(info.tools,tools.length);
  console.log(server,info.ai_interface,names.length,readOnly?'read-only tools':'tools');
  return names;
}
async function call(name,args={},error=false,img=''){
  if (name==='project_get') assert.equal(args.compact,true,'Use compact project summaries');
  const result=await request({name,arguments:args});
  const text=result.content.find(c=>c.type==='text')?.text;
  if(error){
    assert(result.isError,name+' unexpectedly succeeded');
    assert(text?.trim(),name+' returned an empty error');
    return text;
  }
  assert(!result.isError,name+' '+text?.slice(0,300));
  assert.notEqual(result.structuredContent,undefined,name+' missing structured result');
  assert.deepEqual(JSON.parse(text),result.structuredContent,name+' content disagrees with structuredContent');
  invoked.add(name);
  if(img){
    const images=result.content.filter(c=>c.type==='image');
    assert.equal(images.length,1,name);
    assert.equal(images[0].mimeType,'image/png',name);
    const png=Buffer.from(images[0].data,'base64');
    assert.equal(png.subarray(0,8).toString('hex'),'89504e470d0a1a0a',name);
    assert.equal(png.subarray(-8,-4).toString(),'IEND',name);
    fs.writeFileSync(path.join(root,img+'.png'),png,{flag:'wx'});
  }
  return result.structuredContent;
}
async function wait(job){
  const deadline=performance.now()+240_000;
  while(performance.now()<deadline){
    const s=await call('render_status',{job});
    assert.equal(s.job,job);
    if(s.state!=='running')return s;
    await sleep(100);
  }
  await call('render_cancel',{job});
  throw Error('render timeout '+job);
}
const emit=async(name,opts)=>{
  const r=await wait((await call(name,opts)).job);
  assert.equal(r.state,'completed',JSON.stringify(r).slice(0,1200));
  return r;
};
const tenExamples=['TenTwin','TenNaval','TenCollapse','TenArmor','TenTesla','TenChrono','TenMushroom','TenSalvo','TenWeapon'];
try{
const names=await connect(new StdioClientTransport({command:exe,args:['--stdio','--root',root],env:sdkEnv}));
const {presets,examples}=await call('preset_list');
const basicExamples=['EmberDrift','CrownStorm','ChronoGate','Vortex','Splash','Underwater','Stream'];
assert.deepEqual(examples.map(e=>e.id).sort(),[...basicExamples,...tenExamples].sort());
for(const e of examples){
 const first=await call('project_create',{example:e.id});
 assert.equal(first.frame,e.focus);
 const sample=await call('project_get',{compact:true});
 assert.equal(sample.frame,e.focus);
 if(tenExamples.includes(e.id)){
   const graph=await call('simulation_graph_get',{compact:true});
   assert(graph.emitters.length>0,e.id);
   assert.deepEqual(sample.project.simulation,graph,e.id);
   assert((await call('simulation_validate',{frame:e.focus})).valid,e.id);
 }else{
   assert(sample.project.layers.length>=(e.id==='Stream'?2:4),e.id);
   assert((await call('layer_list')).layers.some(l=>l.id===e.layer));
 }
}
if(!focused){
await call('project_create',{preset:0,example:'Vortex'},true);
await call('project_create',{example:'unlisted'},true);
assert.equal(presets.length,7);
assert.equal(presets[6],'超时空球');
await call('project_create',{preset:6});
const orb=(await call('project_get',{compact:true})).project;
assert.equal(orb.frames,85);
assert.equal(orb.size,1000);
assert((await call('parameter_list',{names:['orb.enabled']}))['orb.enabled'].value);
const orbSpec=await call('parameter_list');
assert.equal(orbSpec['orb.enabled'].type,'boolean');
assert.deepEqual(orbSpec['orb.spin'].range,[-5,5]);
for(const k of ['radius','height','spin','density','streak','core','breakup','power','rim','tint','hot']){
  const spec=orbSpec['orb.'+k];
  assert(spec.curve && !spec.simulation);
  assert.equal(spec.type,['rim','tint','hot'].includes(k)?'rgb':'number');
}
await call('simulation_set',{grid:128});
await call('parameter_set',{values:{'orb.spin':-1,'orb.tint':[104,198,255]}});
await call('parameter_set',{values:{'orb.spin':1,'orb.radius':2.1}},true);
await call('curve_set',{parameter:'orb.power',keys:[{frame:18,percent:100},{frame:19,percent:0}]});
const edited=(await call('layer_get',{id:0})).effect;
assert.equal(edited.orb.spin,-1);
assert.equal(edited.curves['orb.power'][1].percent,0);
const layers=await wait((await call('render_layers',{path:'orb-layers',format:'sequence',first:18,last:19,size:256})).job);
assert.equal(layers.state,'completed',JSON.stringify(layers));
assert.equal(layers.frames,10);
assert.deepEqual(fs.readdirSync(root+'/orb-layers').sort(),['fire','orb','smoke','sparks','wave']);
const compareLayer=async(label,i)=>(await call('compare_reference',{
  path:'orb-layers/'+label+'/FX_00'+i+'.png',frame:18+i,width:256
}));
const bright=await compareLayer('orb',0);
assert(bright.reference.alpha_sum>0);
assert.equal(bright.alpha_mae,0);
assert.equal((await compareLayer('orb',1)).reference.alpha_sum,0);
for(const name of ['fire','smoke','sparks','wave'])assert.equal((await compareLayer(name,0)).reference.alpha_sum,0);
const probe=await call('reference_analyze',{path:'orb-layers/orb'});
assert.equal(probe.profile.frame_count,2);
assert.equal((await call('reference_compare',{path:'orb-layers/orb/FX_000.png',frame:18,width:256})).alpha_mae,0);
await call('reference_export',{path:'orb-layers/orb',out:'orb-ref.csv'});
assert(fs.statSync(root+'/orb-ref.csv').size>25);
await call('reference_match',{path:'orb-layers/orb',scale:false,center:false,intensity:true,target:'orb'});
await call('project_save',{path:'orb-current.json'});
await call('project_open',{path:'orb-current.json'});
await call('project_create',{preset:1});
await call('simulation_set',{grid:128,seed:418});
const fields=await call('parameter_list');
assert.equal(Object.keys(fields).length,118);
for(const id of ['diffusion','refinement','chemistry','soot'])assert(fields['fluid.'+id]);
assert.equal((await call('parameter_list'))['fluid.advanced'].type,'boolean');
assert.equal((await call('parameter_list'))['shading.mushroom'].type,'boolean');
assert.equal((await call('parameter_set',{values:{'shading.mist_tail':30}})).frames,126);
await call('parameter_set',{values:{'shading.mist_tail':20480}},true);
assert.equal((await call('parameter_set',{values:{'shading.mist_tail':0}})).frames,96);
const arcSpec=await call('parameter_list');
assert(arcSpec['fx.vapor_lift'].curve && arcSpec['fx.vapor'].type === 'boolean');
await call('parameter_set',{values:{'fx.vapor_lift':2.1}},true);
assert.equal(arcSpec['electric.color'].type,'rgb');
assert.equal(arcSpec['electric.speed'].simulation,false);
for (const k of ['cloud','occlusion','scatter','white_flash','black_flash'])assert(arcSpec['electric.'+k].curve);
await call('parameter_set',{values:{'electric.cloud':1.2,'electric.occlusion':1.3,'electric.scatter':1.75}});
await call('parameter_set',{values:{'electric.occlusion':-1}},true);
await call('parameter_set',{values:{'electric.enabled':true,'electric.ring':1.6,'electric.color':[60,155,255]}});
await call('parameter_set',{values:{'electric.count':45}},true);
await call('curve_set',{parameter:'electric.power',keys:[{frame:0,percent:0},{frame:6,percent:150}]});
await call('parameter_set',{values:{fire:1.25,'shading.sun':53,'fx.wave':true,ash:[80,90,100]}});
await call('parameter_set',{values:{fire:4,smoke:99}},true);
assert.equal((await call('parameter_list',{names:['fire']})).fire.value,1.25);
await call('undo');await call('redo');
assert.equal((await call('parameter_list',{names:['fire']})).fire.value,1.25);
await call('timeline_set',{frames:249,frame:24,fps:30,size:256});
await call('curve_set',{parameter:'fire',keys:[{frame:0,percent:100},{frame:80,percent:0,ease:'Hold'}]});
await call('keyframe_set',{parameter:'fire',frame:8,percent:180,ease:'Linear'});
await call('keyframe_delete',{parameter:'fire',frame:80});
await call('rotation_set',{faces:32,view:5,reverse:true,yaw:33});
await call('rotation_set',{faces:8,view:8},true);
await call('project_save',{path:'工程.json'});
for(const bad of ['../bad.json','工程.json','NUL.json','x.shp','bad.json:stream.json'])await call('project_save',{path:bad},true);
await call('project_open',{path:'工程.json'});
assert.equal((await call('layer_get',{id:0})).effect.curves.fire[1].percent,180);
await call('preview_frame',{frame:6,width:256},false,'frame');
await call('preview_sheet',{frames:[0,3,6,9,12,15,20,31]},false,'sheet');
for(const directions of [8,16,32])await call('preview_directions',{frame:6,width:128,directions},false,'views'+directions);
const metrics=await call('analyze_animation',{last:24,width:128});
assert(metrics.peak_frame!==null&&metrics.max_width>0);
console.log('analysis',metrics);
await call('compare_reference',{frame:6,path:'FX_01.png'},false,'compare');
const fit=await call('auto_fit',{frame:6,width:256,target:0.75},false,'fit');
console.log('fit',fit.before.width,fit.after.width,fit.zoom);
assert(Math.abs(192-Math.max(fit.after.width,fit.after.height))<10);
await call('simulation_reset');
await call('mesh_import',{path:'wall.obj',role:'Solid'});
await call('mesh_import',{path:'travel.glb',append:true,role:'Emit'});
await call('mesh_animation',{clip:0,start:1,speed:1.5,looping:true});
await call('mesh_transform',{frame:2,offset:[0,0.2,0],power:2});
await call('mesh_set_role',{role:'Both',replace:true});
await call('mesh_import',{path:'deform.abc',append:true,role:'Emit'});
await call('mesh_select',{slot:1});
await call('project_save',{path:'meshes.json'});
await call('project_open',{path:'meshes.json'});
assert.equal((await call('project_get',{compact:true})).project.mesh_count,3);
await call('preview_frame',{frame:6,width:256},false,'multi');
await call('mesh_remove');
await call('project_open',{path:'工程.json'});
for(const [n,a] of [['render_animation',{path:'out.png'}],['render_directions',{path:'all',directions:8}],['render_layers',{path:'layers',format:'sequence'}]]){
const r=await wait((await call(n,{...a,last:7})).job);assert.equal(r.state,'completed',JSON.stringify(r));console.log(n,r.frames)
}
assert.equal(fs.readdirSync(root+'/layers/electric').filter(x=>x.endsWith('.png')).length,8);
assert.equal((await call('layer_get',{id:0})).effect.curves['electric.power'][1].percent,150);
for(const [path,options] of [['sprite',{}],['custom',{palette:'sprite/FX.pal',half:false,diffusion:100}]]){
const status=await wait((await call('render_shp',{path,last:11,...options})).job);
assert.equal(status.state,'completed',JSON.stringify(status));
}
assert.deepEqual(fs.readFileSync(root+'/sprite/FX.pal'),fs.readFileSync(root+'/custom/FX.pal'));
const cancel=await call('render_directions',{path:'cancel',directions:32});
await call('render_cancel',{job:cancel.job});assert.equal((await wait(cancel.job)).state,'cancelled');
await call('session_info');
assert((await call('workspace_list')).files.includes('工程.json'));
// All workbench edits are ordinary undoable transactions.
await call('project_create',{preset:0});
await call('simulation_set',{grid:128,draft_grid:128,axis:[0,1,0]});
await call('timeline_set',{frames:24,size:256,first:0,last:8});
await call('parameter_set',{values:{'fluid.eddy':.4,'fluid.swirl':.6,'fluid.heat':1.3,'fluid.wind.0':.3,'fluid.bounce':1.2}});
const spark=(await call('layer_add',{kind:'particles',strip:{start:2,end:11,name:'灰烬'},values:{shape:'Ring',count:180,radius:.29}})).id;
assert.equal((await call('layer_get',{id:spark})).values.count,180);
const mist=(await call('layer_add',{kind:'smoke',strip:{pose:{position:[.2,0,0],scale:.65},speed:1.2}})).id;
await call('layer_update',{id:mist,frames:40,values:{smoke:1.25},strip:{seed:4343,blend:'Screen',rate:[{frame:0,percent:100,ease:'Linear'}]}});
assert.equal((await call('parameter_list',{layer:mist})).smoke.value,1.25);
await call('parameter_set',{layer:mist,values:{'shading.warmth':1.6}});
await call('curve_set',{layer:mist,parameter:'smoke',keys:[]});
await call('keyframe_set',{layer:mist,parameter:'smoke',frame:26,percent:120,handles:[.1,.35,.8,1]});
await call('curve_transform',{layer:mist,parameter:'smoke',selection:[26],target:3,copy:true,delta:-10});
let channel=(await call('layer_get',{id:mist})).effect.curves.smoke;
assert.deepEqual(channel.map(k=>k.frame),[3,26]);assert.equal(channel[0].percent,110);
assert.equal(channel[0].ease,'Bezier');
await call('keyframe_set',{layer:mist,parameter:'smoke',frame:26,percent:120,handles:[.9,.5,.4,1]},true);
await call('keyframe_delete',{parameter:'smoke',layer:mist,frame:26});
await call('layer_pose',{id:spark,frame:2,position:[0,.1,0],opacity:.6});
await call('layer_pose',{id:spark,frame:7,position:[.15,.12,0],opacity:.8});
assert(Math.abs((await call('layer_get',{id:spark})).strip.keys[5].opacity-.8)<1e-6);
await call('layer_update',{id:spark,strip:{locked:true}});
await call('layer_remove',{id:spark},true);
await call('layer_update',{id:spark,strip:{locked:false}});
const twin=(await call('layer_duplicate',{id:spark})).id;
await call('layer_reorder',{id:twin,index:0});
assert.equal((await call('layer_list')).layers[1].id,twin);
await call('layer_remove',{id:twin});
const jet=(await call('layer_add',{kind:'jet',values:{heat:1.1,velocity:[0,.01,0]}})).id;
await call('layer_update',{id:jet,values:{fuel:1.43},strip:{start:3,end:7}});
await call('layer_update',{id:jet,values:{heat:-1}},true);
await call('layer_update',{id:0,strip:{start:2,trim:3,speed:0.5}});
await call('layer_pose',{id:jet,frame:1,scale:1.7},true);
await call('layer_pose',{id:jet,frame:6,scale:1.7});
assert(Math.abs((await call('layer_get',{id:jet})).strip.keys[2].scale-1.7)<1e-5);
await call('layer_update',{id:0,strip:{start:0,trim:0,speed:1}});
await call('particle_texture',{id:spark,path:'../'},true);
const tex=await call('particle_texture',{id:spark,path:'orb-layers/orb'});
assert.equal(tex.frames,2);
assert.equal((await call('layer_get',{id:spark})).texture.frames,2);
assert(!JSON.stringify(await call('project_get',{compact:true})).includes('rgba_z'));
await call('particle_texture',{id:spark,clear:true});
await call('post_set',{values:{shutter:.65,samples:3,exposure:.1,aberration:.001,bloom:.12,distortion:.002}});
await call('post_set',{values:{shutter:10}},true);
await call('graph_set',{template:'Flash'});
const graph=(await call('layer_list')).graph;
assert(graph.enabled&&graph.nodes.length>2);
await call('graph_set',{graph:{enabled:true,nodes:[{id:1,op:{type:'Layer',layer:5678}},{id:2,a:1,op:{type:'Output'}}]}},true);
await call('graph_set',{graph,arrange:true});
await call('preview_sheet',{frames:[3,6,8],width:128},false,'stack');
await call('preview_frame',{layer:mist,frame:8,width:128},false,'layer');
await call('graph_set',{enabled:false});
await call('post_set',{reset:true});
// A smoke-only pass must use the parent clock, pose, retiming and camera.
await call('layer_update',{id:mist,strip:{start:2,trim:1,reverse:true}});
for(const [name,folder] of [['render_layers','components'],['render_animation','isolated']]){
 const s=await wait((await call(name,{layer:mist,path:folder,format:'sequence',first:3,last:5,size:256})).job);
 assert.equal(s.state,'completed',JSON.stringify(s));
}
const componentFrames=fs.readdirSync(root+'/isolated').filter(f=>f.endsWith('.png'));
assert.equal(componentFrames.length,3);
for(const f of componentFrames){
 assert.deepEqual(fs.readFileSync(root+'/components/smoke/'+f),fs.readFileSync(root+'/isolated/'+f));
}
await call('layer_update',{id:0,strip:{locked:true}});
await call('mesh_import',{path:'wall.obj'},true);
await call('layer_update',{id:0,strip:{locked:false}});
await call('layer_remove',{id:mist});
const seeds=(await call('preview_variants',{frame:4,width:128,round:3},false,'seeds')).seeds;
assert.equal(new Set(seeds).size,9);
await call('simulation_set',{grid:192,draft_grid:128});
const proof=await call('preview_variants',{frame:4,width:128,round:3,draft:false});
assert.equal(proof.grid,192);
assert.deepEqual(proof.seeds,seeds);
const fast=await call('preview_variants',{frame:4,width:128,round:3});
assert.equal(fast.grid,128);
assert.deepEqual(fast.seeds,seeds);
await call('simulation_set',{grid:128});
await call('variant_apply',{seed:seeds[5]});
assert.equal((await call('project_get',{compact:true})).project.seed,seeds[5]);
await call('timeline_set',{stretch:true,frames:32,backwards:true,loop_blend:6,apng_loop:true});
assert.equal((await call('layer_list')).apng_loop,true);
assert.equal((await wait((await call('render_animation',{path:'loop.png',first:0,last:2})).job)).state,'completed');
const loop=fs.readFileSync(root+'/loop.png'),actl=loop.indexOf('acTL');
assert(actl>0);assert.equal(loop.readUInt32BE(actl+8),0);
assert((await call('layer_list')).backwards);
await call('undo');
await call('project_save',{path:'multi-project.json'});
await emit('render_tracks',{path:'tracks',ids:[0,spark,jet],format:'sequence',first:3,last:5});
assert.equal(fs.readdirSync(root+'/tracks').length,3);
await emit('render_vdb',{path:'baked',first:5,last:7});
const vol=(await call('vdb_import',{path:'baked',grid:128,start:5})).id;
assert.equal((await call('layer_get',{id:vol})).volume.frames,3);
await call('preview_frame',{layer:vol,frame:6,width:256},false,'vdb');
await call('project_save',{path:'vdb-project.json'});
await call('project_open',{path:'vdb-project.json'});
assert.equal((await call('layer_get',{id:vol})).volume.studio,true);
const batch=await emit('render_queue',{path:'queued',projects:['multi-project.json','vdb-project.json']});
assert.equal(batch.results.length,2);
for(const r of batch.results)assert(fs.existsSync(path.join(root,'queued',r.path)));
await runV3({call,emit,root,client:api,invoked});
await runV4({call,emit,root,client:api,invoked});
await runWorkbench({call,emit,root,client:api,invoked});
}
const {runV10}=await import('./mcp_v10.mjs');
await runV10({call,emit,root,request,invoked,writableCatalog});
if(!focused){
  assert.deepEqual(names.filter(k=>!invoked.has(k)),[]);
  console.log('All 168 tools exercised, including rejection-only checks on both game launch routes');
}
}finally{await client?.close()}
const proc=spawn(exe,['--http','0','--root',root,'--project','sdk10.json','--read-only'],{stdio:['ignore','pipe','inherit'],windowsHide:true});
try{
const started=await once(proc.stdout,'data',{signal:AbortSignal.timeout(20_000)});
const {url,read_only}=JSON.parse(started[0].toString());
assert.equal(read_only,true);
assert.equal(new URL(url).hostname,'127.0.0.1');
const names=await connect(new StreamableHTTPClientTransport(new URL(url)),true);
assert(names.includes("glb_inspect")&&!names.includes("glb_export")&&!names.includes("effect_game_tune"));
assert(!names.includes('effect_deliver')&&!names.includes('effect_game_test'));
assert(!names.includes('project_save'));
await call('parameter_set',{values:{fire:2}},true);
await call('preview_frame',{frame:3,width:128,draft:true},false,'http');
const rpc=url.replace(/mcp$/,'call');
const fetchLocal=(url,options={})=>fetch(url,{...options,redirect:'error',signal:AbortSignal.timeout(15_000)});
const response=await fetchLocal(rpc,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({name:'preset_list'})});
assert.equal((await response.json()).result.presets.length,7);
assert.equal((await fetchLocal(rpc,{method:'POST',headers:{'content-type':'application/json',origin:'https://invalid.invalid'},body:'{}'})).status,403);
assert.equal((await fetchLocal(new URL('/mcp',url))).status,404);
const {runReadOnly}=await import('./mcp_v10.mjs');
await runReadOnly({call,root,names,request,writableCatalog,focused});
}finally{
  try{await client?.close()}finally{
    if(proc.exitCode===null && proc.signalCode===null){
      const exited=once(proc,'exit',{signal:AbortSignal.timeout(10_000)});
      proc.kill();
      await exited;
    }
  }
}
const cliOptions={cwd:root,windowsHide:true,timeout:90_000,maxBuffer:8*1024*1024,encoding:'utf8',stdio:['ignore','pipe','pipe']};
const cli=(...args)=>JSON.parse(execFileSync(exe,args,cliOptions));
cli('--new','cli.json','--preset','2');
cli('--preview','cli.json','--frame','8','--draft');
assert(fs.existsSync(root+'/preview.png'));
const studio=path.join(path.dirname(exe),path.basename(exe)==='OreoFX-MCP.exe'?'Oreo-Workbench.exe':'oreofx-studio.exe');
const cfg=cli('--config','--root',root,'--read-only');
assert(cfg.mcpServers.oreofx.args.includes('--read-only'));
const {runConsole}=await import('./mcp_v10.mjs');
await runConsole({cli,cliOptions,exe,studio,root,writableCatalog});
try{
await connect(new StdioClientTransport({command:studio,args:['--mcp','--root',root,'--project','sdk10.json','--read-only'],env:sdkEnv}),true);
const opened=await call('project_get',{compact:true});
assert(opened.project.simulation?.emitters.length>0);
assert.deepEqual(await call('simulation_graph_get',{compact:true}),opened.project.simulation);
}finally{await client?.close()}
execFileSync(studio,['--preview','cli.json','--frame','3','--out','studio.png','--draft'],cliOptions);
assert(fs.existsSync(root+'/studio.png'));
console.log('MCP + CLI PASS');
