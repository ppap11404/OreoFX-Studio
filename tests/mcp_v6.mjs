// SPDX-License-Identifier: GPL-3.0-only
// Current native client/server contract. No external assets or gameplay
// installation required. The separate Solo test covers actual game launch.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

export async function runWorkbench({call, client,invoked,root}){
 const file=name=>path.join(root,name);
 const read=()=>call('project_get',{compact:true});
 const info=await call('effect_info',{min_interface:'5.0'});
 assert(info.features.includes('glb_viewer'));
 const lib=await call('motion_library');
 assert.equal(lib.count,35);
 for(const clip of lib.clips)assert((await call('motion_library',{clip})).frames>1);
 fs.copyFileSync(path.resolve('assets/motion/clips/Walk_forwards.glb'),file('walk-only.glb'));
 const clipOnly=await call('asset_import',{path:'walk-only.glb',new_scene:true});
 assert(clipOnly.actor.bones>=60&&clipOnly.actor.frames>8&&!clipOnly.model);
 await call('motion_apply',{new_scene:true,clip:'Walk_forwards'});
 const orig=await read();
 assert(orig.project.stage.actor.bones>=60);
 const hand=await call('stage_info',{frame:3});
 assert(hand.pose.markers['bone:hand_r']);
 const pose={values:{keyframes:{Head:{0:[0,0,0],6:[0,28,0]}}},edits:[{bone:'spine_03',frame:0,end:9,wave:true,degrees:[0,0,9]}]};
 await call('motion_edit',{...pose,dry_run:true});
 assert.equal((await read()).revision,orig.revision);
 await call('motion_edit',{...pose,if_revision:orig.revision});
 await call('motion_edit',{edits:[{bone:'not-a-joint',frame:0}]},true);
 for(const ext of ['json','bvh','glb']){
   let saved=await call('motion_export',{path:'pose.'+ext});
   assert(saved.bytes>300);
 }
 await call('motion_export',{path:'for-biped',format:'biped'});
 const actor=await call('asset_import',{new_scene:true,path:'pose.glb'});
 assert.equal(actor.actor.frames,orig.project.stage.actor.frames);
 await call('asset_import',{new_scene:true,path:'pose.json'});
 const two=await call('asset_import',{path:'travel.glb',role:'model'});
 assert(two.model.nodes>0);
 const scene=await call('glb_inspect',{frame:4});
 assert(scene.nodes[0].target==='node:0');
 const setting={attach_bone:'hand_r',transform:{size:.15},sockets:{nozzle:[0,[0,0,0]]},keys:{0:{0:{},7:{rotation:[0,22,0]}}}};
 await call('glb_set',{values:setting});
 await call('glb_set',{values:{solo:900000}},true);
 await call('stage_update',{brief:'动作、挂点和世界光验证',mount:{target:'socket:nozzle',size:.2},shadow:true});
 await call('scene_light',{preset:'grass',values:{light:{azimuth:38}}});
 await call('stage_update',{light:{azimuth:42}});
 const probe=await call('light_info');
 assert(probe.fixed_world&&probe.sun===42);
 const inspect=await call('stage_info',{frame:6});
 for(const k of [0,1])assert(Math.abs(inspect.pose.markers.model.pixel[k]-inspect.pose.markers['bone:hand_r'].pixel[k])<1e-3);
 await call('glb_compare',{width:128,modes:['lit','material','normals','wire']},false,'model-review');
 await call('glb_export',{path:'with-prop.glb',mode:'assembly'});
 await call('glb_export',{path:'original.glb',mode:'source'});
 assert(fs.readFileSync(file('original.glb')).equals(fs.readFileSync(file('travel.glb'))));
 await call('project_save',{path:'stage.json'});
 await call('timeline_set',{fps:32,frames:24,first:0,last:23});
 for(const mode of ['model','assembly']){
   const path='timed-'+mode+'.glb';
   await call('glb_export',{path,mode});
   const back=await call('asset_import',{path,new_scene:true,dry_run:true});
   assert.deepEqual(back.timeline,{first:0,last:23,frames:24,fps:32});
   if(mode==='model')assert.equal(back.model.clips[0].sample_rate,32);
   else assert.equal(back.actor.fps,32);
 }
 console.log('Model and assembled skeleton retain all 24 frames at 32 fps PASS');
 await call('asset_import',{path:'with-prop.glb',new_scene:true,role:'model'});
 const merged=await call('glb_inspect',{count:200});
 const anchor=merged.nodes.find(n=>n.name==='Oreo_Mount');
 assert(anchor&&merged.nodes[anchor.parent].name==='hand_r');
 await call('project_open',{path:'stage.json'});
 assert.deepEqual((await call('stage_info',{frame:6})).pose,inspect.pose);
 assert(JSON.stringify(await call('project_get',{compact:true})).length<160000);
 console.log('Workbench GLB, 35 clips, composite and baked attachment PASS');

 await call('effect_create',{family:'splash',grid:128,size:256,frames:36,seed:5501});
 const q=await read();
 assert(!(await call('render_budget',{vram_mib:10})).feasible);
 assert.equal((await read()).revision,q.revision);
 const budget=await call('render_budget',{min_grid:128,max_grid:128,max_size:384,output_mib:10});
 assert.equal(budget.chosen.size,256);
 await call('liquid_engine',{material:'water',detail:true,values:{grid:48,iterations:8,engine:'apic'}});
 const material=await call('liquid_info',{frames:[3,9]});
 assert(material.samples.at(-1).gpu.nodes>0);
 const surface=await call('liquid_surface',{path:'wet.glb',frame:9,resolution:64});
 assert(surface.triangles>0);
 const exchange=await call('fluid_bake',{start_fire:true,options:{passes:1}});
 assert(exchange.hot_cells>0&&exchange.evaporated_volume>0);
 assert(!(await call('fluid_info')).stale);
 await call('project_save',{path:'wet.json'});
 const jobs=await call('queue_plan',{projects:['stage.json','wet.json','wet.json']});
 assert(jobs.images>0&&jobs.reuse_opportunities>0);
 await call('fluid_bake',{clear:true});
 console.log('Liquid GPU transport, coupled bake and schedule PASS');

 await call('effect_create',{family:'splash',grid:128,size:512,seed:25513});
 const raw=await call('effect_phases',{samples:23,width:128},false,'phases');
 assert(raw.peaks);
 const fit=await call('target_fit',{targets:{width_cells:3.2,apex:18,impact:41,fade:65},width:128,samples:74,iterations:4,locks:['seed','sun']});
 assert(fit.accepted&&fit.after_loss<fit.before_loss);
 await call('style_learn',{id:'Whitewater',title:'飞沫'});
 await call('liquid_engine',{material:'acid'});
 await call('style_learn',{id:'Foaming',title:'酸性飞沫'});
 assert((await call('style_catalog',{query:'Whitewater'})).total>=1);
 const mix={styles:['Whitewater','Foaming'],weights:[.92,.08]};
 await call('style_distance',mix);
 const mixed=await call('style_apply',mix);
 assert(mixed.improved&&mixed.before>mixed.after);
 await call('sprite_finish',{preset:'game'});
 await call('parameter_set',{values:{zoom:4}});
 const repair=await call('effect_repair',{iterations:8,width:96,samples:20,expect_fade:true,locks:['colors']});
 assert(repair.accepted&&repair.after.score<repair.before.score);
 const denied=await client.callTool({name:'effect_game_tune',arguments:{out:'../outside',attempts:13}});
 assert(denied.isError);
 invoked.add('effect_game_tune');
 console.log('Reverse fit, local palette mixing and repair PASS');
}
