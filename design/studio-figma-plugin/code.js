// Raphael Studio · design v1: builds six 1600 x 1000 boards on a new page.
// Figma desktop → Plugins → Development → Import plugin from manifest… → run it once.
// Same script as the Figma MCP build (boards 01-03 of file BiZXcg1mK9TdtDukLXd7ke), plus 04-06,
// which the MCP's Starter-plan call limit cut off. Never deletes pages; each run makes a new one.
(async () => {
try {
await Promise.all(['Regular','Medium','Semi Bold','Bold'].map(s=>figma.loadFontAsync({family:'Inter',style:s})));
const page=figma.createPage(); page.name='Raphael Studio · v1 (plugin build)';
await figma.setCurrentPageAsync(page);
const P=h=>{h=h.replace('#','');return{r:parseInt(h.slice(0,2),16)/255,g:parseInt(h.slice(2,4),16)/255,b:parseInt(h.slice(4,6),16)/255}};
const S=(h,o=1)=>({type:'SOLID',color:P(h),opacity:o});
const INK='#e6eef7',MUT='#a9bccd',FAINT='#8197ab',ACC='#7db4ff',CTX='#ffd28a',GOOD='#9be3c2';
const ids=[];
function rect(p,x,y,w,h,f,o=1,r=0,name){const n=figma.createRectangle();n.resize(Math.max(w,0.01),Math.max(h,0.01));n.fills=f?[S(f,o)]:[];n.cornerRadius=r;if(name)n.name=name;p.appendChild(n);n.x=x;n.y=y;return n}
function ell(p,x,y,w,h,f,o=1){const n=figma.createEllipse();n.resize(w,h);n.fills=f?[S(f,o)]:[];p.appendChild(n);n.x=x;n.y=y;return n}
function fr(p,name,x,y,w,h,f,o=1,r=0){const n=figma.createFrame();n.name=name;n.resize(w,h);n.fills=f?[S(f,o)]:[];n.cornerRadius=r;n.clipsContent=true;p.appendChild(n);n.x=x;n.y=y;return n}
function tx(p,s,x,y,size=12,col=INK,st='Regular',w=0,al){const n=figma.createText();n.fontName={family:'Inter',style:st};n.fontSize=size;n.characters=s;n.fills=[S(col)];if(w){n.textAutoResize='HEIGHT';n.resize(w,n.height)}if(al)n.textAlignHorizontal=al;p.appendChild(n);n.x=x;n.y=y;return n}
function stroke(n,c='#ffffff',o=.15,w=1){n.strokes=[S(c,o)];n.strokeWeight=w;return n}
function glass(p,name,x,y,w,h,o=.80){const n=fr(p,name,x,y,w,h,'#162230',o,8);stroke(n);n.effects=[{type:'BACKGROUND_BLUR',blurType:'NORMAL',radius:14,visible:true},{type:'DROP_SHADOW',color:{r:0,g:0,b:0,a:.4},offset:{x:0,y:4},radius:14,spread:0,visible:true,blendMode:'NORMAL'}];return n}
function tri(p,x,y,s){const v=figma.createVector();v.vectorPaths=[{windingRule:'NONZERO',data:`M 0 0 L ${s} ${s*.58} L 0 ${s*1.16} Z`}];v.fills=[S('#ffffff')];p.appendChild(v);v.x=x;v.y=y;return v}
function icon(p,x,y,kind,s=22){if(kind==='play'){ell(p,x,y,s,s,'#3fae5a');tri(p,x+s*.38,y+s*.25,s*.38);return}
 const b=rect(p,x,y,s,s,ACC,.12,5);stroke(b,ACC,.7);
 if(kind==='add'){tx(p,'+',x+s*.28,y-s*.08,s*.8,ACC,'Medium')}else if(kind==='dot'){ell(p,x+s*.3,y+s*.3,s*.4,s*.4,ACC,.9)}else{rect(p,x+s*.27,y+s*.27,s*.46,s*.46,ACC,.85,2)}}
function check(p,x,y,on){const b=rect(p,x,y,12,12,on?ACC:'#0c1620',on?.9:.7,3);stroke(b,'#58728c',1);if(on)tx(p,'✓',x+2,y-2,10,'#0c1620','Bold')}
function field(p,x,y,w,val,drop){const b=rect(p,x,y,w,20,'#0c1620',.72,4);stroke(b,'#58728c',.9);tx(p,val,x+6,y+3,11,INK);if(drop)tx(p,'⌄',x+w-14,y-1,12,MUT)}
function slider(p,x,y,w,t,val){rect(p,x,y+9,w-40,3,'#58728c',.8,2);rect(p,x,y+9,(w-40)*t,3,ACC,1,2);ell(p,x+(w-40)*t-6,y+4,12,12,'#e6eef7');tx(p,val,x+w-34,y+3,11,INK)}
function backdrop(b){rect(b,0,0,1600,1000,'#1a2431');const L=[[120,620,520,'#c9784a',.55],[1250,40,420,'#b36a3c',.45],[1380,640,460,'#d07a3a',.5],[600,-120,600,'#3a5a78',.6],[300,180,380,'#4a3a6e',.5],[900,520,500,'#2f5a6a',.45]];for(const[x,y,s,c,o]of L){const e=ell(b,x,y,s,s,c,o);e.effects=[{type:'LAYER_BLUR',blurType:'NORMAL',radius:120,visible:true}]}rect(b,0,0,1600,1000,'#08101a',.35,0,'Readability veil')}
function ribbon(b,groups){let x=8;for(const g of groups){const gx=x;let ix=x+6;for(const it of g.items){
 if(it.k==='big'){if(it.on){const h=rect(b,ix-4,64,it.w||60,66,ACC,.2,4);stroke(h,ACC,.6)}icon(b,ix+((it.w||60)-8)/2-11,70,it.icon||'box',22);tx(b,it.label,ix-4,98,11,INK,'Regular',(it.w||60),'CENTER');ix+=(it.w||60)+4}
 else if(it.k==='small'){let mw=0;it.rows.forEach((r,i)=>{rect(b,ix,70+i*23,12,12,ACC,.5,3);const t=tx(b,r,ix+18,68+i*23,11,INK);mw=Math.max(mw,t.width)});ix+=mw+30}
 else if(it.k==='fields'){it.rows.forEach((r,i)=>{tx(b,r[0],ix,70+i*23,11,FAINT);field(b,ix+(it.lw||62),66+i*23,it.fw||70,r[1],r[2])});ix+=(it.lw||62)+(it.fw||70)+12}
 else if(it.k==='checks'){let mw=0;it.rows.forEach((r,i)=>{check(b,ix,70+i*23,r[1]);const t=tx(b,r[0],ix+18,68+i*23,11,r[1]?INK:MUT);mw=Math.max(mw,t.width)});ix+=mw+30}}
 const w=Math.max(ix-gx,60);tx(b,g.cap,gx,131,10,FAINT,'Regular',w,'CENTER');rect(b,gx+w,64,1,76,'#9ab8d0',.22);x=gx+w+6}}
function shell(bx,by,name,active,ctx,o){const b=fr(page,name,bx,by,1600,1000,'#1a2431');ids.push(b.id);backdrop(b);
 rect(b,0,0,1600,30,'#6c4cc0',.95,0,'Title bar');rect(b,9,7,16,16,'#ffffff',.9,4);rect(b,13,11,8,8,'#6c4cc0',1,2);tx(b,'Raphael Studio',34,8,12,'#ffffff','Medium');tx(b,'—      ☐      ✕',1490,7,12,'#ffffff');
 const rb=glass(b,'Title and ribbon glass',0,30,1600,118,.70);rb.cornerRadius=0;
 const tabs=['Home','Character','Voice','Animations','Wheel','Agent'];let x=12;tx(b,'☰',x,35,13,INK);x+=30;
 for(const t of tabs){const w=t.length*7+26;if(t===active){const h=rect(b,x,33,w,24,ACC,.22,4);stroke(h,ACC,.7);}tx(b,t,x,38,12,t===active?ACC:INK,t===active?'Semi Bold':'Regular',w,'CENTER');x+=w+4}
 if(ctx){const w=ctx.length*7+30;rect(b,x+8,33,w,24,'#7a4a0c',.6,4);tx(b,ctx,x+8,38,12,CTX,'Medium',w,'CENTER')}
 tx(b,'Raphael  /  Studio · Saber’s desktop',1320,38,11,MUT,'Regular',268,'RIGHT');rect(b,0,58,1600,1,'#9ab8d0',.22);
 ribbon(b,o.ribbon);
 const pr=glass(b,'Project',6,154,232,76);tx(pr,'Project',12,8,12,INK,'Semi Bold');tx(pr,'RAPHAEL',12,30,9,FAINT,'Medium');tx(pr,'v0.1.1 · deployed build · 4 processes',12,46,11,MUT);
 const pl=glass(b,'Pipeline',6,236,232,204);tx(pl,'PIPELINE',12,10,9,FAINT,'Medium');
 const steps=[['Character','3D · raphael'],['Clothes','outfits 3'],['Voice','F5 · TRT'],['Animations','27 slots'],['Pose wheel','8 / 8'],['Agent model','qwen3.5 4B']];
 steps.forEach((s,i)=>{const y=30+i*28;if(i===o.step){const h=rect(pl,8,y-3,216,24,ACC,.22,4);stroke(h,ACC,.7)}tx(pl,'0'+(i+1),14,y+2,10,FAINT);icon(pl,36,y+1,i===o.step?'dot':'box',14);tx(pl,s[0],58,y+1,12,INK,i===o.step?'Semi Bold':'Regular');tx(pl,s[1],140,y+3,10,MUT,'Regular',76,'RIGHT')});
 const src=glass(b,'Live processes',6,446,232,150);tx(src,'LIVE PROCESSES',12,10,9,FAINT,'Medium');
 [['raphael-agent','connected · hub'],['overlay','Qt · 2D / 3D host'],['raphael-voice','F5 TensorRT · Kokoro'],['Godot renderer','3D body box'],['Ollama','qwen3.5-text:4b']].forEach((r,i)=>{ell(src,12,32+i*22,7,7,GOOD);tx(src,r[0],26,28+i*22,11,INK);tx(src,r[1],110,28+i*22,10,MUT,'Regular',110,'RIGHT')});
 const lt=glass(b,'Later',6,602,232,70);tx(lt,'LATER',12,10,9,FAINT,'Medium');tx(lt,o.later||'Keyed clip editor · planned for a later phase',12,28,11,MUT,'Regular',208);
 const dt=glass(b,'Document tabs',244,154,1072,28,.72);let dx=8;o.views.forEach((v,i)=>{const w=v.length*7+34;if(i===0){const h=rect(dt,dx,3,w,22,ACC,.22,4);stroke(h,ACC,.7)}icon(dt,dx+6,8,i===0?'dot':'box',12);tx(dt,v,dx+22,7,11,INK,i===0?'Semi Bold':'Regular');dx+=w+6});
 tx(dt,o.desc,dx+10,7,11,MUT);const pw=o.pill.length*6.2+24;rect(dt,1072-pw-8,4,pw,20,'#1f4a3a',.85,10);tx(dt,o.pill,1072-pw-8,8,10,GOOD,'Medium',pw,'CENTER');
 const vp=fr(b,'Viewport',244,188,1072,722,'#122030',.9,6);stroke(vp,'#ffffff',.12);
 for(let gx=0;gx<1072;gx+=44)rect(vp,gx,0,1,722,'#2a3b4d',.35);for(let gy=0;gy<722;gy+=44)rect(vp,0,gy,1072,1,'#2a3b4d',.35);
 tx(vp,o.vpTitle,12,12,12,INK,'Semi Bold');tx(vp,o.vpSub,12,30,10,MUT);
 if(o.gizmo!==false){const gz=[[996,34,'#3d7fe0','Z'],[1024,50,'#7aa43a','Y'],[1030,76,'#d84a4a','X']];for(const[gx,gy,c,l]of gz){rect(vp,1010,64,Math.abs(gx-1010)+1,1,c,.6);ell(vp,gx-10,gy-10,20,20,c);tx(vp,l,gx-4,gy-7,11,'#ffffff','Bold')}}
 rect(vp,0,696,1072,26,'#0c1620',.6);tx(vp,o.hint,12,702,10,MUT);tx(vp,o.hintR,700,702,10,MUT,'Regular',360,'RIGHT');
 const ms=glass(b,'Stat cards',244,916,1072,54,.78);o.metrics.forEach((m,i)=>{const mx=12+i*268;if(i)rect(ms,mx-12,10,1,34,'#9ab8d0',.22);tx(ms,m[0],mx,8,9,FAINT,'Medium');const t=tx(ms,m[1],mx,22,18,INK,'Bold');tx(ms,m[2],mx+t.width+8,28,10,MUT)});
 const sc=glass(b,'Scene',1322,154,272,o.sceneH||210);tx(sc,o.sceneTitle||'Scene',12,8,12,INK,'Semi Bold');rect(sc,0,30,272,1,'#9ab8d0',.22);
 o.scene.forEach((r,i)=>{const y=40+i*25;if(r[2]){const h=rect(sc,8,y-3,256,22,ACC,.22,4);stroke(h,ACC,.7)}if(r[3]!==undefined)check(sc,14,y+2,r[3]);else icon(sc,14,y+1,'box',13);tx(sc,r[0],34,y,11,INK,r[2]?'Semi Bold':'Regular');if(r[1])tx(sc,r[1],150,y+1,10,MUT,'Regular',110,'RIGHT')});
 const py=154+(o.sceneH||210)+6;const pp=glass(b,'Properties',1322,py,272,970-py);tx(pp,'Properties',12,8,12,INK,'Semi Bold');rect(pp,0,30,272,1,'#9ab8d0',.22);tx(pp,o.propHead,12,42,9,FAINT,'Medium');
 let yy=62;for(const r of o.props){if(r[0]==='§'){yy+=8;tx(pp,r[1],12,yy,9,FAINT,'Medium');yy+=20;continue}if(r[0]==='¶'){const t=tx(pp,r[1],12,yy,10,MUT,'Regular',248);yy+=t.height+10;continue}if(r[0]==='btn'){const h=rect(pp,12,yy,248,26,ACC,.2,5);stroke(h,ACC,.8);tx(pp,r[1],12,yy+6,11,ACC,'Semi Bold',248,'CENTER');yy+=34;continue}
  tx(pp,r[0],12,yy+3,11,FAINT);const k=r[2]||'text';if(k==='drop')field(pp,104,yy,156,r[1],1);else if(k==='slider')slider(pp,104,yy,156,r[3],r[1]);else if(k==='check')check(pp,104,yy+4,r[1]);else if(k==='link')tx(pp,r[1],104,yy+3,11,ACC,'Regular',156);else tx(pp,r[1],104,yy+3,11,INK,'Regular',156);yy+=27}
 rect(b,0,976,1600,24,'#0c1620',.85,0,'Status bar');tx(b,o.status,12,981,11,INK);let sx=1588;for(const s of [...o.statusR].reverse()){const t=tx(b,s,0,981,11,s.startsWith('●')?GOOD:MUT);sx-=t.width;t.x=sx;sx-=22}
 tx(page,name,bx,by-40,22,'#1a2431','Bold');return {b,vp,sc,pp}}
// her: a stand-in silhouette (silver hair, ruby eyes, navy coat, teal scarf); o = opacity
function her(p,cx,fy,h,o=1){const a=(n)=>{n.opacity=o;return n};
 a(ell(p,cx-h*.28,fy-h*.04,h*.56,h*.08,'#000000',.35));a(rect(p,cx-h*.11,fy-h*.8,h*.22,h*.62,'#c9d1e3',1,h*.08));a(rect(p,cx-h*.07,fy-h*.24,h*.05,h*.22,'#1d2433',1,2));a(rect(p,cx+h*.02,fy-h*.24,h*.05,h*.22,'#1d2433',1,2));
 a(rect(p,cx-h*.17,fy-h*.66,h*.34,h*.46,'#28344d',1,h*.06));a(rect(p,cx-h*.22,fy-h*.62,h*.06,h*.3,'#28344d',1,h*.03));a(rect(p,cx+h*.16,fy-h*.62,h*.06,h*.3,'#28344d',1,h*.03));
 a(rect(p,cx-h*.15,fy-h*.68,h*.3,h*.06,'#2fb7a8',1,h*.03));a(rect(p,cx-h*.025,fy-h*.6,h*.05,h*.36,'#d9b45a',1,2));a(ell(p,cx-h*.1,fy-h*.9,h*.2,h*.22,'#f1d9c8'));a(rect(p,cx-h*.12,fy-h*.93,h*.24,h*.09,'#dfe5f1',1,h*.05));
 a(ell(p,cx-h*.055,fy-h*.8,h*.03,h*.035,'#c2283b'));a(ell(p,cx+h*.025,fy-h*.8,h*.03,h*.035,'#c2283b'))}

// ---------- 01 · Character & outfit
let B=shell(0,0,'01 · Character & outfit','Character',null,{step:0,
 ribbon:[{cap:'Body',items:[{k:'big',label:'2D art'},{k:'big',label:'3D body',on:1,icon:'dot'}]},
  {cap:'Outfit',items:[{k:'small',rows:['Wear outfit…','Add VRM model…','Add sprite pack…']}]},
  {cap:'Form',items:[{k:'big',label:'Chibi',on:1,w:52},{k:'big',label:'Serious',w:56},{k:'checks',rows:[['Chibi only',false],['Auto serious',false],['Hold sword',true]]}]},
  {cap:'Render · 3D',items:[{k:'fields',rows:[['Scale','2.0',1],['MSAA','2',1],['Height','100 %']]}]},
  {cap:'Preview',items:[{k:'big',label:'Show on desktop',icon:'play',w:92},{k:'checks',rows:[['Eyes follow cursor',true],['Turntable',true],['Floor grid',true]]}]},
  {cap:'Apply',items:[{k:'big',label:'Apply'},{k:'big',label:'Save'}]}],
 views:['3D body','2D sprite','Wireframe'],desc:'Her bodies, outfits and forms',pill:'live · applies on Apply',
 vpTitle:'Live preview',vpSub:'raphael / raphael.vrm · serious form',hint:'Drag orbit · Right-drag pan · Wheel zoom · Home frame her',hintR:'Godot preview instance · render 1.0 × MSAA 0',
 metrics:[['OUTFITS','3','usable of 3 configured'],['BODY','3D','Godot 4.7 renderer box'],['RENDER','2.0 × 2','~580 MiB GPU on desktop'],['CHANGES','1','Save writes character.toml']],
 scene:[['Raphael · raphael.vrm','3D',1,true],['Chibi form','godot',0,true],['Serious form','godot',0,true],['Sword at hip','',0,true],['Floor & grid','',0,true],['Outfit thumbnails','',0,false]],
 propHead:'OUTFIT',props:[['Outfit','raphael','drop'],['Body','3D model','drop'],['Chibi rig','godot:overlay3d#raphael.vrm'],['Serious rig','godot:overlay3d#raphael.vrm'],['Map','rigs/raphael_3d.toml','link'],['§','SIZE & PACE'],['Height','100 %','slider',.5],['Walk pace','1.0×','slider',.45],['§','PANEL'],['Font','Electroharmonix','drop'],['Text size','14 px','drop'],['¶','Switching plays her transform puff on the desktop; form, mood and facing stay. Outfits whose model file is missing are greyed out.'],['btn','Wear on desktop']],
 status:'Opened Raphael · current outfit raphael (3D)',statusR:['● Agent hub connected','Overlay · voice · Godot live','1 unsaved change']});
her(B.vp,536,560,420);
{const e=ell(B.vp,326,520,420,90,null);stroke(e,ACC,.35);}
[['Chibi form',1],['Serious form',0]].forEach((c,i)=>{const h=rect(B.vp,12+i*104,56,96,22,i?'#0c1620':ACC,i?.6:.22,11);stroke(h,i?'#58728c':ACC,.8);tx(B.vp,c[0],12+i*104,60,11,i?MUT:ACC,'Medium',96,'CENTER')});
{const oc=glass(B.vp,'Outfit carousel',236,590,600,96,.82);[['chibi','sprites · 3D serious',0],['raphael','VRM · both forms',1],['rimuru','VRM · both forms',0],['+ Add','VRM or sprite pack',0]].forEach((c,i)=>{const x=10+i*147;const h=rect(oc,x,10,138,76,c[2]?ACC:'#0c1620',c[2]?.2:.5,6);stroke(h,c[2]?ACC:'#58728c',.8);if(i<3)her(oc,x+28,78,60);tx(oc,c[0],x+56,26,12,INK,'Semi Bold');tx(oc,c[1],x+56,44,10,MUT,'Regular',78)});}

// ---------- 02 · Voice
B=shell(1700,0,'02 · Voice','Voice',null,{step:2,
 ribbon:[{cap:'Engine',items:[{k:'big',label:'F5 clone',on:1,icon:'dot'},{k:'big',label:'Kokoro'}]},
  {cap:'Voice',items:[{k:'small',rows:['Reference clip…','Reference text…','Kokoro voices (54)']}]},
  {cap:'Tuning',items:[{k:'fields',rows:[['Speed','0.90'],['NFE','8',1],['Idle unload','600 s']]}]},
  {cap:'F5 runtime',items:[{k:'fields',lw:52,fw:110,rows:[['Engine','onnx · TensorRT',1],['EP','trt16ln',1],['Status','loaded']]}]},
  {cap:'Test',items:[{k:'big',label:'Say line',icon:'play'},{k:'small',rows:['Stop','Replay last','Clear history']}]},
  {cap:'Apply',items:[{k:'big',label:'Apply'},{k:'big',label:'Save'}]}],
 views:['Waveform','Lip sync','History'],desc:'Swap and test her voice',pill:'voice_tune → raphael-voice',
 vpTitle:'Say this line',vpSub:'F5 · reference clip A · speed 0.90 · NFE 8',hint:'Enter says the line · Esc stops · lines are rendered, not cached',hintR:'Times are illustrative until measured',
 metrics:[['ENGINE','F5','TensorRT worker'],['SPEED','0.90×','Kokoro speaks at 1.0'],['NFE','8','flow steps a sentence'],['LAST TEST','—','say a line to measure']],
 sceneTitle:'Voices',sceneH:230,scene:[['F5 · reference clip A','active',1],['F5 · reference clip B',''],['Kokoro · bf_emma','preset'],['Kokoro · bf_isabella','preset'],['Kokoro · af_heart','preset'],['+ Add reference clip…',''],['Whisper STT · small.en','ct2rs']],
 propHead:'VOICE',props:[['Engine','F5 (own voice)','drop'],['Reference','clip A · 9.4 s','drop'],['Transcript','“Understood. Analysis…”'],['Speed','0.90','slider',.45],['NFE','8','slider',.15],['§','RUNTIME (restart voice)'],['F5 engine','onnx · TensorRT','drop'],['Execution','trt16ln','drop'],['Idle unload','600 s'],['§','KOKORO'],['Voice','bf_emma','drop'],['¶','Apply sends voice_tune to the agent, which relays it to the voice process and resends it when voice reconnects. Engine/EP changes need a voice restart.'],['btn','Say test line']],
 status:'Voice ready · F5 loaded (TensorRT)',statusR:['● Agent hub connected','voice-rs · F5 worker up','Unsaved: speed']});
{const vp=B.vp;const inp=rect(vp,40,70,860,44,'#0c1620',.8,8);stroke(inp,ACC,.7);tx(vp,'Yes, Sir. The analysis is complete — shall I open the report?',56,83,15,INK);icon(vp,912,73,'play',38);tx(vp,'Say',960,84,13,INK,'Semi Bold');
 for(let i=0;i<120;i++){const a=Math.abs(Math.sin(i*.37)*Math.sin(i*.11+1))*90+6;rect(vp,40+i*8.2,250-a/2,4.5,a,i<70?ACC:'#58728c',i<70?.9:.5,2)}
 rect(vp,40+70*8.2,150,2,200,'#ffffff',.9);tx(vp,'1.84 s',40+70*8.2+6,150,10,INK);
 tx(vp,'LIP SYNC · mouth open (RMS → ParamMouthOpenY)',40,370,9,FAINT,'Medium');for(let i=0;i<96;i++){const a=Math.abs(Math.sin(i*.5)*Math.cos(i*.13))*40;rect(vp,40+i*10.2,440-a,7,a+1,GOOD,.6,1)}
 const hs=glass(vp,'Test history',40,470,990,210,.82);tx(hs,'TEST HISTORY',14,10,9,FAINT,'Medium');const cols=['Line','Engine','Speed / NFE','First audio','Whole line'];[14,520,640,760,880].forEach((x,i)=>tx(hs,cols[i],x,32,10,FAINT,'Medium'));
 [['Yes, Sir. The analysis is complete — shall I open the report?','F5 · TRT','0.90 / 8','0.4 s','1.8 s'],['Good morning, Saber. You have two classes today.','F5 · TRT','0.90 / 8','0.4 s','2.1 s'],['Understood.','Kokoro','1.00','0.2 s','0.6 s'],['Confirmed. Paused.','F5 · TRT','0.95 / 6','0.3 s','0.9 s']].forEach((r,j)=>{const y=54+j*34;if(!j)rect(hs,6,y-6,978,28,ACC,.15,4);[14,520,640,760,880].forEach((x,i)=>tx(hs,r[i],x,y,11,i?MUT:INK));});}

// ---------- 03 · Animations
B=shell(3400,0,'03 · Animations','Animations','Clip tools',{step:3,
 ribbon:[{cap:'Library',items:[{k:'big',label:'Add Mixamo FBX…',icon:'add',w:96},{k:'small',rows:['Add keyed clip…','Open anims folder','Rebake this take']}]},
  {cap:'Slot',items:[{k:'small',rows:['New slot','Duplicate slot','Reset to keyed']}]},
  {cap:'Take',items:[{k:'fields',lw:44,fw:70,rows:[['Start','0.00 s'],['End','0 · full'],['Lift','0.00 m']]}]},
  {cap:'Options',items:[{k:'checks',rows:[['Loop',true],['Keep height',false],['Vary takes',true]]}]},
  {cap:'Play',items:[{k:'big',label:'Play',icon:'play',w:52},{k:'big',label:'Play on desktop',w:92}]},
  {cap:'Apply',items:[{k:'big',label:'Save cfg'}]}],
 views:['3D body','2D sprite','Skeleton'],desc:'Clip slots, Mixamo takes and keyed clips',pill:'overlay3d/clip_sources.cfg',
 vpTitle:'Talk · happy hand gesture.fbx',vpSub:'take 2 of 5 · loops · random take each loop',hint:'Space play/pause · , . step frame · drag the trim handles',hintR:'Baked take cache: only the changed take rebakes',
 metrics:[['SLOTS','27','in clip_sources.cfg'],['TAKES','5','in Talk'],['LENGTH','2.6 s','trimmed 0.0 – 0.0'],['FALLBACK','keyed','clips.gd when files missing']],
 sceneTitle:'Clip slots',sceneH:330,scene:[['Idle','2 takes'],['Talk','5 takes',1],['AnswerPoint','1 · once'],['Answer','1 take'],['Think','2 takes'],['Analyse','1 take'],['Notice','1 take'],['Happy','1 take'],['Surprised','1 take'],['Pout','2 takes'],['Upset','1 take'],['+ 16 more…','Held … Wave']],
 propHead:'SLOT · TALK',props:[['Takes','5 files','drop'],['Selected','happy hand gesture.fbx','drop'],['Start','0.00 s'],['End','0 (to the end)'],['Loop',true,'check'],['Keep height',false,'check'],['Vary',true,'check'],['Lift','0.00 m','slider',.5],['§','PER FILE'],['Override','none','drop'],['¶','Takes stay in overlay3d/anims/mixamo (out of git). Saving rewrites only this slot’s section in clip_sources.cfg; comments and other slots are kept.'],['btn','Save slot']],
 status:'Talk · 5 takes · playing in preview',statusR:['● Agent hub connected','Godot preview · 30 fps','Unsaved: Talk']});
{const vp=B.vp;her(vp,536,500,380);
 const tl=glass(vp,'Timeline',12,520,1048,166,.86);tx(tl,'TIMELINE',12,10,9,FAINT,'Medium');for(let s=0;s<=6;s++){tx(tl,(s*.5).toFixed(1)+' s',150+s*140,10,9,FAINT);rect(tl,150+s*140,26,1,130,'#9ab8d0',.2)}
 [['Idle-breathing.fbx'],['Talking-normal.fbx'],['happy hand gesture.fbx',1],['acknowledging.fbx'],['lengthy head nod.fbx']].forEach((r,i)=>{const y=32+i*25;tx(tl,r[0],12,y+3,10,r[1]?INK:MUT,r[1]?'Semi Bold':'Regular');const w=[700,820,728,560,610][i];const c=rect(tl,150,y,w,18,r[1]?ACC:'#58728c',r[1]?.45:.35,4);if(r[1]){stroke(c,ACC,.9);rect(tl,150,y-2,4,22,'#ffffff');rect(tl,150+w-4,y-2,4,22,'#ffffff')}});
 rect(tl,150+392,22,2,138,CTX);ell(tl,150+387,18,12,12,CTX);}

// ---------- 04 · Pose wheel
B=shell(0,1150,'04 · Pose wheel','Wheel',null,{step:4,
 ribbon:[{cap:'Slot',items:[{k:'big',label:'Assign',on:1,icon:'dot'},{k:'big',label:'Clear'},{k:'small',rows:['Move left','Move right','Reset all 8']}]},
  {cap:'Selected slot',items:[{k:'fields',lw:44,fw:96,rows:[['Slot','3 of 8',1],['Label','Think'],['Hold','6 s']]}]},
  {cap:'Icon',items:[{k:'small',rows:['Render from 3D body','Use 2D pose frame','Pick image…']}]},
  {cap:'2D fallback',items:[{k:'fields',lw:44,fw:110,rows:[['Pose','think',1],['Mood','thinking',1]]}]},
  {cap:'Test',items:[{k:'big',label:'Open wheel on desktop',icon:'play',w:120}]},
  {cap:'Apply',items:[{k:'big',label:'Apply'},{k:'big',label:'Save'}]}],
 views:['Wheel','Preview pose','2D fallback'],desc:'8 fixed slots · drag from the library onto a slot',pill:'character.toml [wheel]',
 vpTitle:'Animation wheel',vpSub:'Right-click on her opens it · clockwise from the top',hint:'Drag a library item onto a segment · click a segment to select · Del clears',hintR:'Icons: silhouettes rendered from her 3D body',gizmo:false,
 metrics:[['SLOTS','8 / 8','fixed ring'],['3D TAKES','2','Mixamo, baked once'],['2D FALLBACKS','8','sprite poses'],['CHANGED','1 slot','Apply to try it']],
 sceneTitle:'Animation library',sceneH:380,scene:[['Wave','pose'],['Cheer','pose'],['Think','pose',1],['Look around','pose'],['Stretch','pose'],['Dance','pose'],['Sit','pose'],['Sleep','pose'],['Happy · Happy.fbx','clip slot'],['Surprised','clip slot'],['Hanging Idle.fbx','take'],['Bow.fbx  (new)','take'],['+ Add Mixamo FBX…','']],
 propHead:'SLOT 3 · TOP-RIGHT',props:[['Label','Think'],['Plays','think · pose','drop'],['Kind','pose (Stage.perform)'],['Hold','6 s','slider',.3],['Sound','click','drop'],['§','2D BODY'],['Fallback','think pose','drop'],['§','ICON'],['Icon','rendered · think.png','link'],['¶','A 3D-only take still needs a 2D pose here so the slot works with the sprite body. Slots never grow past 8.'],['btn','Apply wheel']],
 status:'Wheel · slot 3 selected',statusR:['● Agent hub connected','Overlay will reload the wheel','1 slot changed']});
{const vp=B.vp;const cx=430,cy=370,R=250,ri=.5;const L=['Wave','Cheer','Think','Look around','Stretch','Dance','Sit','Bow  (new)'];
 her(vp,820,610,380,.9);
 for(let i=0;i<8;i++){const c=(-90+i*45)*Math.PI/180,g=1.6*Math.PI/180,h=22.5*Math.PI/180;const e=figma.createEllipse();e.resize(2*R,2*R);vp.appendChild(e);e.x=cx-R;e.y=cy-R;e.arcData={startingAngle:c-h+g,endingAngle:c+h-g,innerRadius:ri};
  const sel=i===2,neu=i===7;e.fills=[S(sel?'#2fb7a8':'#ffffff',sel?.55:.12)];stroke(e,neu?CTX:'#ffffff',neu?.9:.35,neu?2:1);e.effects=[{type:'BACKGROUND_BLUR',blurType:'NORMAL',radius:10,visible:true}];
  const rm=R*(1+ri)/2,lx=cx+Math.cos(c)*rm,ly=cy+Math.sin(c)*rm;rect(vp,lx-12,ly-26,24,30,'#ffffff',.9,10);ell(vp,lx-7,ly-38,14,14,'#ffffff',.9);tx(vp,L[i],lx-50,ly+8,11,sel?'#ffffff':INK,sel?'Bold':'Medium',100,'CENTER');tx(vp,String(i+1),cx+Math.cos(c)*(R+16)-4,cy+Math.sin(c)*(R+16)-7,11,FAINT,'Medium')}
 tx(vp,'Think',cx-60,cy-10,16,'#ffffff','Bold',120,'CENTER');tx(vp,'slot 3 · pose',cx-60,cy+12,10,MUT,'Regular',120,'CENTER');
 const dg=glass(vp,'Drag ghost',560,470,150,34,.9);stroke(dg,CTX,.9);tx(dg,'Bow.fbx  → slot 8',12,10,11,CTX,'Semi Bold');}

// ---------- 05 · Agent model
B=shell(1700,1150,'05 · Agent model','Agent',null,{step:5,
 ribbon:[{cap:'Model',items:[{k:'fields',lw:50,fw:130,rows:[['Chat','qwen3.5-text:4b',1],['Vision','qwen3.5:4b',1],['Embed','nomic-embed-text',1]]},{k:'small',rows:['Refresh from Ollama']}]},
  {cap:'Sampling',items:[{k:'fields',lw:76,fw:60,rows:[['Temperature','0.4'],['Context','8192',1],['Keep alive','120s']]}]},
  {cap:'Tools',items:[{k:'checks',rows:[['Per-turn selection',true],['Quick replies',true],['Embed on GPU',false]]}]},
  {cap:'Selection',items:[{k:'fields',lw:52,fw:50,rows:[['Families','3'],['Margin','0.03'],['Min sim','0.35']]}]},
  {cap:'Test',items:[{k:'big',label:'Send test turn',icon:'play',w:84}]},
  {cap:'Apply',items:[{k:'big',label:'Apply'},{k:'big',label:'Restart agent',w:76}]}],
 views:['Test chat','Tool trace','Timings'],desc:'Her model, sampling and tools',pill:'%APPDATA%\\ChibiAgent\\config.toml',
 vpTitle:'Test turn',vpSub:'Sent as Saber · tools confirm as usual · not saved to memory',hint:'Enter sends · confirmations show here and on her HUD',hintR:'Live: temperature, keep-alive, tools · model: next turn',gizmo:false,
 metrics:[['MODEL','4B','qwen3.5-text · Ollama'],['TEMPERATURE','0.4','steadier tool choice'],['KEEP ALIVE','120 s','then unloaded'],['TOOLS SENT','3','families a turn (of 14)']],
 sceneTitle:'Tool families',sceneH:400,scene:[['windows','4 tools',0,true],['files','9 tools',0,true],['mail','2 tools',0,true],['calendar','1 tool',0,true],['memory','3 tools',0,true],['reminders','',0,true],['media','',1,true],['web','confirmed',0,true],['lookup','confirmed',0,true],['system','',0,true],['screen','vision model',0,true],['clipboard','',0,true],['shell','confirmed',0,false],['recycle','confirmed',0,true]],
 propHead:'MODEL',props:[['Chat model','qwen3.5-text:4b','drop'],['Temperature','0.40','slider',.4],['num_ctx','8192','drop'],['Keep alive','120s','drop'],['§','TOOL SELECTION'],['Families','3','slider',.2],['Margin','0.03','slider',.15],['Min sim','0.35','slider',.35],['Sticky turns','2'],['Quick replies',true,'check'],['¶','Writes overrides to your config.toml; the shipped defaults stay. Model swaps reload on her next turn.'],['btn','Apply to agent']],
 status:'Agent · Ollama up · qwen3.5-text:4b warm',statusR:['● Agent hub connected','Ollama 127.0.0.1:11434','2 unsaved']});
{const vp=B.vp;const msg=(y,who,text,me)=>{const w=me?420:560,x=me?1072-w-40:40;const g=glass(vp,who,x,y,w,10,me?.6:.82);if(me)g.fills=[S(ACC,.22)];tx(g,who,14,10,10,me?ACC:GOOD,'Semi Bold');const t=tx(g,text,14,28,13,INK,'Regular',w-28);g.resize(w,t.height+42);return y+t.height+56};
 let y=70;y=msg(y,'Saber','Pause the music and tell me what’s on tomorrow.',1);
 const ch=(x,y,s,c)=>{const w=s.length*6.1+18;const r=rect(vp,x,y,w,20,'#0c1620',.75,10);stroke(r,c,.7);tx(vp,s,x,y+4,10,c,'Medium',w,'CENTER');return x+w+6};
 let cx=40;cx=ch(cx,y-6,'families: media 0.61 · calendar 0.58 · reminders 0.44',ACC);cx=ch(cx,y-6,'media_control ✓',GOOD);cx=ch(cx,y-6,'calendar_events ✓',GOOD);y+=26;
 y=msg(y,'Raphael','Confirmed. Paused. Tomorrow you have Signals and Systems at nine and a lab at two, Sir.',0);
 let x2=40;['first word 0.9 s','whole reply 2.4 s','prompt 1,812 tok','eval 46 tok/s'].forEach(s=>{x2=ch(x2,y-6,s,MUT)});
 tx(vp,'Timings and families above are illustrative; the studio shows the agent’s measured values.',40,y+24,10,FAINT);
 const inp=rect(vp,40,640,920,40,'#0c1620',.82,8);stroke(inp,ACC,.7);tx(vp,'Type a test line for her…',56,652,13,FAINT);icon(vp,972,641,'play',38);}

// ---------- 06 · Desktop cat · spec
const C=fr(page,'06 · Desktop cat · spec',3400,1150,1600,1000,'#1a2431');ids.push(C.id);backdrop(C);tx(page,'06 · Desktop cat · spec',3400,1110,22,'#1a2431','Bold');
const base=['................','..o........o....','.obo......obo...','.obnoooooonbo...','.obbbbbbbbbbo...','.obebbbbbbebo...','.obbbbbnbbbbo...','..obbbbbbbbo....','...obbbbbbo.....','..obbbbbbbbo....','.obbbbbbbbbbo.o.','.obbbbbbbbbbobbo','.obbbbbbbbbbbbo.','.obbobbbbobbbo..','..oo.oooo.ooo...','................'];
const blink=base.map(r=>r.replace(/e/g,'o'));const flick=base.slice();flick[9]='..obbbbbbbbo.o..';flick[10]='.obbbbbbbbbbobo.';flick[11]='.obbbbbbbbbbbo..';
const PAL={white:{o:'#2a2a33',b:'#f4f1ea',e:'#3a7d44',n:'#e89aa6'},black:{o:'#cfc8bd',b:'#17161b',e:'#f2c14e',n:'#b56576'},orange:{o:'#2a1608',b:'#b5531c',e:'#6fbf73',n:'#f0a07a'}};
function cat(p,x,y,px,pal,map){const g=fr(p,'cat',x,y,16*px,16*px,null);map.forEach((row,j)=>{for(let i=0;i<16;i++){const c=row[i];if(c!=='.')rect(g,i*px,j*px,px,px,pal[c])}});return g}
{const t1=glass(C,'Title',24,24,1552,80,.8);tx(t1,'Desktop cat · opens Raphael Studio',20,14,22,INK,'Bold');tx(t1,'16 × 16 pixel art, its own tiny always-on-top window in the bottom-left corner of the primary monitor. It samples the desktop under itself and wears white, black or dark orange, whichever stands out. Double-click opens the studio.',20,46,12,MUT,'Regular',1500);}
[['On a dark wallpaper → white','#1d2836','white'],['On a light window → black','#e9edf2','black'],['On mid blue / grey → dark orange','#5d7fa8','orange']].forEach((s,i)=>{const g=glass(C,s[0],24+i*520,120,504,330,.85);const bg=fr(g,'desktop',12,40,480,240,s[1],1,6);rect(bg,0,200,480,40,'#10161f',.92);rect(bg,10,212,16,16,'#7db4ff',.9,3);cat(bg,30,200-96,6,PAL[s[2]],base);tx(g,s[0],12,12,13,INK,'Semi Bold');tx(g,'contrast pick · hysteresis 1.25× · 250 ms cross-fade',12,292,10,MUT)});
{const fg=glass(C,'Idle frames',24,466,1040,300,.85);tx(fg,'IDLE ANIMATIONS',16,12,9,FAINT,'Medium');
[['Sit · breathe',base],['Blink',blink],['Tail flick',flick],['Sleep (after 5 min)',blink]].forEach((f,i)=>{const x=16+i*256;rect(fg,x,34,240,210,'#0c1620',.6,6);cat(fg,x+40,44,10,PAL.white,f[1]);tx(fg,f[0],x+10,252,12,INK,'Semi Bold');if(i===3)tx(fg,'z  Z',x+170,50,18,ACC,'Bold')});
tx(fg,'Also: groom, ear twitch, yawn, stretch on wake, glance at the cursor when it is near. 6–8 fps while animating, 0 fps between idles.',16,276,11,MUT,'Regular',1000);}
{const pg=glass(C,'Palettes',1080,466,496,300,.85);tx(pg,'PALETTES (indexed: o outline · b body · e eyes · n nose/ears)',16,12,9,FAINT,'Medium');
Object.entries(PAL).forEach(([k,p],i)=>{const y=40+i*82;cat(pg,16,y,4,p,base);tx(pg,k==='orange'?'dark orange':k,96,y+6,13,INK,'Semi Bold');Object.values(p).forEach((c,j)=>{const r=rect(pg,96+j*86,y+30,22,22,c,1,4);stroke(r,'#ffffff',.3);tx(pg,c,122+j*86,y+34,10,MUT)})});}
{const pl=glass(C,'Placement',24,782,760,194,.85);tx(pl,'HOME · BOTTOM-LEFT OF THE PRIMARY MONITOR',16,12,9,FAINT,'Medium');const mon=fr(pl,'monitor',16,34,300,148,'#3a5a78',1,4);rect(mon,0,128,300,20,'#10161f',.95);cat(mon,8,128-32,2,PAL.white,base);const hl=rect(mon,6,92,36,36,null);stroke(hl,CTX,.9,1);
tx(pl,'• Sits on the taskbar’s top edge, 12 px from the left (work-area bottom-left).\n• 4× scale at 100 % DPI (64 px window); integer scale per monitor DPI.\n• Drag to move; right-click → Go home · Hide cat · Open studio.\n• Hidden while a fullscreen app is in front (checked with each sample).',336,34,11,INK,'Regular',410);}
{const bh=glass(C,'Budget',800,782,776,194,.85);tx(bh,'BUDGET & SAMPLING',16,12,9,FAINT,'Medium');
tx(bh,'• Own process: raphael-cat.exe (Rust, Win32 layered window, no GPU context).\n• Target ≤ 8 MB private, ≤ 0.1 % CPU idle — measured, not assumed.\n• Samples a 3× area under itself once a second (GDI BitBlt, window excluded from capture).\n• Picks the colour with the best WCAG contrast; switches only when clearly better.\n• Double-click → starts raphael-studio.exe or focuses it (single instance).',16,34,11,INK,'Regular',740);}

figma.viewport.scrollAndZoomIntoView(page.children.filter(n=>n.type==='FRAME'));
figma.closePlugin('Raphael Studio: built '+ids.length+' boards on "'+page.name+'"');
} catch (e) { figma.closePlugin('Raphael Studio build failed: '+(e && e.message ? e.message : e)); }
})();
