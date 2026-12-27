// SPDX-License-Identifier: GPL-3.0-only
// npm install --prefix test-output/node-client --ignore-scripts @modelcontextprotocol/sdk@1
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
console.log('Workspace',root);
const sleep=ms=>new Promise(r=>setTimeout(r,ms));
for(const name of ['travel.glb','deform.abc','FX_01.png','FX_01.json'])fs.copyFileSync('test-output/'+name,root+'/'+name);
fs.copyFileSync('tests/wall.obj',root+'/wall.obj');
let client;
const invoked=new Set();
async function connect(transport){
client=new Client({name:'OreoFXTests',version:'1.6.0'});
await client.connect(transport);
const list=await client.listTools();
console.log(client.getServerVersion(),list.tools.length,'tools');
return list.tools.map(t=>t.name);
}
async function call(name,args={},error=false,img=''){
const result=await client.callTool({name,arguments:args});
if(error){assert(result.isError,name);return}
assert(!result.isError,name+' '+result.content[0]?.text?.slice(0,200));
invoked.add(name);
if(img){
const png=Buffer.from(result.content.find(c=>c.type==='image').data,'base64');
assert.equal(png.subarray(1,4).toString(),'PNG');fs.writeFileSync(path.join(root,img+'.png'),png);
}
return result.structuredContent;
}
async function wait(job){
for(let i=0;i<600;i++){const s=await call('render_status',{job});if(s.state!=='running')return s;await sleep(100)}
throw Error('render timeout')
}
try{
const names=await connect(new StdioClientTransport({command:exe,args:['--stdio','--root',root]}));
const presets=(await call('preset_list')).presets;
assert.equal(presets.length,7);
assert.equal(presets[6],'超时空球');
await call('project_create',{preset:6});
const orb=(await call('project_get')).project;
assert.equal(orb.frames,85);
assert.equal(orb.size,1000);
assert(orb.orb.enabled);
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
const edited=(await call('project_get')).project;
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
await call('project_open',{path:'FX_01.json'});
await call('project_create',{preset:1});
await call('simulation_set',{grid:128,seed:418});
assert.equal(Object.keys(await call('parameter_list')).length,87);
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
assert.equal((await call('project_get')).project.fire,1.25);
await call('undo');await call('redo');
assert.equal((await call('project_get')).project.fire,1.25);
await call('timeline_set',{frames:249,frame:24,fps:30,size:256});
await call('curve_set',{parameter:'fire',keys:[{frame:0,percent:100},{frame:80,percent:0,ease:'Hold'}]});
await call('keyframe_set',{parameter:'fire',frame:8,percent:180,ease:'Linear'});
await call('keyframe_delete',{parameter:'fire',frame:80});
await call('rotation_set',{faces:32,view:5,reverse:true,yaw:33});
await call('rotation_set',{faces:8,view:8},true);
await call('project_save',{path:'工程.json'});
for(const bad of ['../bad.json','工程.json','NUL.json','x.shp','bad.json:stream.json'])await call('project_save',{path:bad},true);
await call('project_open',{path:'工程.json'});
assert.equal((await call('project_get')).project.curves.fire[1].percent,180);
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
assert.equal((await call('project_get')).meshes.length,3);
await call('preview_frame',{frame:6,width:256},false,'multi');
await call('mesh_remove');
await call('project_open',{path:'工程.json'});
for(const [n,a] of [['render_animation',{path:'out.png'}],['render_directions',{path:'all',directions:8}],['render_layers',{path:'layers',format:'sequence'}]]){
const r=await wait((await call(n,{...a,last:7})).job);assert.equal(r.state,'completed',JSON.stringify(r));console.log(n,r.frames)
}
assert.equal(fs.readdirSync(root+'/layers/electric').filter(x=>x.endsWith('.png')).length,8);
assert.equal((await call('project_get')).project.curves['electric.power'][1].percent,150);
for(const [path,options] of [['sprite',{}],['custom',{palette:'sprite/FX.pal',half:false,diffusion:100}]]){
const status=await wait((await call('render_shp',{path,last:11,...options})).job);
assert.equal(status.state,'completed',JSON.stringify(status));
}
assert.deepEqual(fs.readFileSync(root+'/sprite/FX.pal'),fs.readFileSync(root+'/custom/FX.pal'));
const cancel=await call('render_directions',{path:'cancel',directions:32});
await call('render_cancel',{job:cancel.job});assert.equal((await wait(cancel.job)).state,'cancelled');
await call('session_info');
assert((await call('workspace_list')).files.includes('工程.json'));
assert.deepEqual(names.filter(k=>!invoked.has(k)),[]);
}finally{await client?.close()}
const proc=spawn(exe,['--http','0','--root',root,'--read-only'],{stdio:['ignore','pipe','inherit']});
try{
const {url}=JSON.parse((await once(proc.stdout,'data'))[0].toString());
const names=await connect(new StreamableHTTPClientTransport(new URL(url)));
assert(!names.includes('project_save'));
assert((await call('session_info')).read_only);
await call('parameter_set',{values:{fire:2}},true);
await call('preview_frame',{frame:3,width:128,draft:true},false,'http');
const rpc=url.replace(/mcp$/,'call');
const response=await fetch(rpc,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({name:'preset_list'})});
assert.equal((await response.json()).result.presets.length,7);
assert.equal((await fetch(rpc,{method:'POST',headers:{'content-type':'application/json',origin:'https://invalid.invalid'},body:'{}'})).status,403);
assert.equal((await fetch(new URL('/mcp',url))).status,404);
}finally{await client?.close();proc.kill()}
const cli=(...args)=>JSON.parse(execFileSync(exe,args,{cwd:root}).toString());
cli('--new','cli.json','--preset','2');
cli('--preview','cli.json','--frame','8','--draft');
assert(fs.existsSync(root+'/preview.png'));
const studio=path.join(path.dirname(exe),'OreoFX-Studio.exe');
const cfg=cli('--config','--root',root,'--read-only');
assert(cfg.mcpServers.oreofx.args.includes('--read-only'));
try{
await connect(new StdioClientTransport({command:studio,args:['--mcp','--root',root,'--project','工程.json','--read-only']}));
assert.equal((await call('project_get')).project.frames,249);
}finally{await client?.close()}
execFileSync(studio,['--preview','cli.json','--frame','3','--out','studio.png','--draft'],{cwd:root});
assert(fs.existsSync(root+'/studio.png'));
console.log('MCP + CLI PASS');
