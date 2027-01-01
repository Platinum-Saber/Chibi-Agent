// Her 3D body in the studio: three.js + @pixiv/three-vrm, set up like Splat to Model's viewer.ts (a 48°
// perspective camera, OrbitControls with left/middle orbit and right pan, an 8 m GridHelper of 32,
// the same axis gizmo, a render loop that never idles). Clip slots play their Mixamo takes from
// clip_sources.cfg, retargeted onto her humanoid bones the way three-vrm's Mixamo example does, with
// raphael.gd's per-take settings (start / end trim, lift, keep_height). Slots without takes are keyed
// in clips.gd (Godot code): she stands in her rest pose and the caller says so.
import * as THREE from 'three';
import { OrbitControls } from 'three/addons/controls/OrbitControls.js';
import { GLTFLoader } from 'three/addons/loaders/GLTFLoader.js';
import { FBXLoader } from 'three/addons/loaders/FBXLoader.js';
import { VRMLoaderPlugin, VRMUtils, type VRM } from '@pixiv/three-vrm';

export type Take = { path: string; url: string; name: string; start?: number; end?: number; lift?: number; keep_height?: boolean };
export type Axis = 'x' | 'y' | 'z';
const FPS = 30; // Mixamo takes' frame rate (for trimming)
const FRAME_MS = 1000 / 30 - 1; // the 3D view's frame budget (1 ms slack so 60 Hz vsync lands every other frame)

/** Mixamo bone -> VRM humanoid bone (three-vrm's example map). */
const MIXAMO: Record<string, string> = {
  mixamorigHips: 'hips', mixamorigSpine: 'spine', mixamorigSpine1: 'chest', mixamorigSpine2: 'upperChest', mixamorigNeck: 'neck', mixamorigHead: 'head',
  mixamorigLeftShoulder: 'leftShoulder', mixamorigLeftArm: 'leftUpperArm', mixamorigLeftForeArm: 'leftLowerArm', mixamorigLeftHand: 'leftHand',
  mixamorigLeftHandThumb1: 'leftThumbMetacarpal', mixamorigLeftHandThumb2: 'leftThumbProximal', mixamorigLeftHandThumb3: 'leftThumbDistal',
  mixamorigLeftHandIndex1: 'leftIndexProximal', mixamorigLeftHandIndex2: 'leftIndexIntermediate', mixamorigLeftHandIndex3: 'leftIndexDistal',
  mixamorigLeftHandMiddle1: 'leftMiddleProximal', mixamorigLeftHandMiddle2: 'leftMiddleIntermediate', mixamorigLeftHandMiddle3: 'leftMiddleDistal',
  mixamorigLeftHandRing1: 'leftRingProximal', mixamorigLeftHandRing2: 'leftRingIntermediate', mixamorigLeftHandRing3: 'leftRingDistal',
  mixamorigLeftHandPinky1: 'leftLittleProximal', mixamorigLeftHandPinky2: 'leftLittleIntermediate', mixamorigLeftHandPinky3: 'leftLittleDistal',
  mixamorigRightShoulder: 'rightShoulder', mixamorigRightArm: 'rightUpperArm', mixamorigRightForeArm: 'rightLowerArm', mixamorigRightHand: 'rightHand',
  mixamorigRightHandThumb1: 'rightThumbMetacarpal', mixamorigRightHandThumb2: 'rightThumbProximal', mixamorigRightHandThumb3: 'rightThumbDistal',
  mixamorigRightHandIndex1: 'rightIndexProximal', mixamorigRightHandIndex2: 'rightIndexIntermediate', mixamorigRightHandIndex3: 'rightIndexDistal',
  mixamorigRightHandMiddle1: 'rightMiddleProximal', mixamorigRightHandMiddle2: 'rightMiddleIntermediate', mixamorigRightHandMiddle3: 'rightMiddleDistal',
  mixamorigRightHandRing1: 'rightRingProximal', mixamorigRightHandRing2: 'rightRingIntermediate', mixamorigRightHandRing3: 'rightRingDistal',
  mixamorigRightHandPinky1: 'rightLittleProximal', mixamorigRightHandPinky2: 'rightLittleIntermediate', mixamorigRightHandPinky3: 'rightLittleDistal',
  mixamorigLeftUpLeg: 'leftUpperLeg', mixamorigLeftLeg: 'leftLowerLeg', mixamorigLeftFoot: 'leftFoot', mixamorigLeftToeBase: 'leftToes',
  mixamorigRightUpLeg: 'rightUpperLeg', mixamorigRightLeg: 'rightLowerLeg', mixamorigRightFoot: 'rightFoot', mixamorigRightToeBase: 'rightToes',
};

/** A Mixamo take (FBX, or an avatar's own idle as a Mixamo-named GLB) as a clip on this VRM's
 *  normalized bones, trimmed and with raphael.gd's settings. `align`: mixamo.gd's avatar calibration. */
async function retarget(take: Take, vrm: VRM, align = false): Promise<THREE.AnimationClip> {
  let asset: THREE.Object3D, animations: THREE.AnimationClip[];
  if (/\.glb$/i.test(take.path ?? take.url)) {
    const gltf = await new GLTFLoader().loadAsync(take.url);
    asset = gltf.scene; animations = gltf.animations;
    asset.updateMatrixWorld(true);
  } else {
    const fbx = await new FBXLoader().loadAsync(take.url);
    asset = fbx; animations = fbx.animations;
  }
  const source = THREE.AnimationClip.findByName(animations, 'mixamo.com') ?? animations[0];
  if (!source) throw Error(`${take.name}: no animation in the file`);
  const tracks: THREE.KeyframeTrack[] = [];
  const restInverse = new THREE.Quaternion(), parentRest = new THREE.Quaternion(), q = new THREE.Quaternion(), v = new THREE.Vector3();
  const motionHips = asset.getObjectByName('mixamorigHips')?.position.y ?? 1;
  const vrmHips = Math.abs(vrm.humanoid.getNormalizedBoneNode('hips')!.getWorldPosition(v).y - vrm.scene.getWorldPosition(new THREE.Vector3()).y);
  const scale = vrmHips / motionHips;
  const vrm0 = vrm.meta?.metaVersion === '0';
  for (const track of source.tracks) {
    const [rig, prop] = track.name.split('.');
    const bone = MIXAMO[rig];
    const node = bone ? vrm.humanoid.getNormalizedBoneNode(bone as any) : null;
    const src = asset.getObjectByName(rig);
    if (!node || !src) continue;
    src.getWorldQuaternion(restInverse).invert();
    src.parent!.getWorldQuaternion(parentRest);
    if (track instanceof THREE.QuaternionKeyframeTrack) {
      const values = track.values.slice();
      for (let i = 0; i < values.length; i += 4) {
        q.fromArray(values, i).premultiply(parentRest).multiply(restInverse).toArray(values, i);
      }
      tracks.push(new THREE.QuaternionKeyframeTrack(`${node.name}.${prop}`, track.times, values.map((x, i) => vrm0 && i % 2 === 0 ? -x : x)));
    } else if (track instanceof THREE.VectorKeyframeTrack && bone === 'hips') {
      const values = track.values.map((x, i) => (vrm0 && i % 3 !== 1 ? -x : x) * scale);
      if (take.keep_height) { const y0 = values[1]; for (let i = 1; i < values.length; i += 3) values[i] = y0; }
      tracks.push(new THREE.VectorKeyframeTrack(`${node.name}.${prop}`, track.times, values));
    }
  }
  if (align) tracks.push(...faceTracks(source, asset, vrm));
  let clip = new THREE.AnimationClip(take.name, source.duration, align ? calibrate(tracks, asset, vrm) : tracks);
  const start = take.start ?? 0, end = take.end ?? 0;
  if (start > 0 || end > 0) {
    clip = THREE.AnimationUtils.subclip(clip, take.name, Math.round(start * FPS), Math.round((end > 0 ? end : clip.duration) * FPS), FPS);
  }
  return clip;
}

/** mixamo.gd's SPRUNG: bones the springs own (hair, skirts, soft body) or unnamed ones. */
const SPRUNG = /hair|bangs|skirt|skrit|tassel|ribbon|tail|braid|ponytail|earring|chest_|breast|butt|thigh_fatty|belly|^Bone\d/i;
/** Each VRM's raw bones at rest (name -> rotation, position), taken when it loads. */
const restOf = new WeakMap<VRM, Map<string, [THREE.Quaternion, THREE.Vector3]>>();

/** mixamo.gd's extra bones: an avatar idle's face and helper bones (lips, brows, eyelids, twists) on
 *  her raw bones of the same name and parent, as the change from their rest in local space. */
function faceTracks(source: THREE.AnimationClip, asset: THREE.Object3D, vrm: VRM): THREE.KeyframeTrack[] {
  const rest = restOf.get(vrm); if (!rest) return [];
  const out: THREE.KeyframeTrack[] = [];
  const q = new THREE.Quaternion(), inv = new THREE.Quaternion(), v = new THREE.Vector3();
  for (const track of source.tracks) {
    const [name, prop] = track.name.split('.');
    if (MIXAMO[name] || SPRUNG.test(name) || !rest.has(name)) continue;
    const src = asset.getObjectByName(name), her = vrm.scene.getObjectByName(name);
    if (!src || !her || !src.parent || !her.parent) continue;
    const parentOk = src.parent.name === her.parent.name
      || (MIXAMO[src.parent.name] && vrm.humanoid.getRawBoneNode(MIXAMO[src.parent.name] as any) === her.parent);
    if (!parentOk) continue;
    const [hq, hp] = rest.get(name)!;
    if (prop === 'quaternion' && track instanceof THREE.QuaternionKeyframeTrack) {
      inv.copy(src.quaternion).invert();
      const values = track.values.slice();
      for (let i = 0; i < values.length; i += 4) q.fromArray(values, i).premultiply(inv).premultiply(hq).toArray(values, i);
      out.push(new THREE.QuaternionKeyframeTrack(`${her.name}.quaternion`, track.times, values));
    } else if (prop === 'position' && track instanceof THREE.VectorKeyframeTrack) {
      const values = track.values.slice();
      for (let i = 0; i < values.length; i += 3) v.fromArray(values, i).sub(src.position).add(hp).toArray(values, i);
      out.push(new THREE.VectorKeyframeTrack(`${her.name}.position`, track.times, values));
    }
  }
  return out;
}

/** mixamo.gd's `align` for avatars: the game rigs' T-pose isn't Mixamo's (forearms and hands ~15°
 *  forward), which bent-elbow takes magnify. Each normalized bone's world rotation becomes the take's
 *  world change times the turn from her rest direction to the take's rest direction; the per-bone
 *  tracks are resampled at the take's frames and turned back into normalized local rotations. */
function calibrate(tracks: THREE.KeyframeTrack[], asset: THREE.Object3D, vrm: VRM): THREE.KeyframeTrack[] {
  const h = vrm.humanoid;
  h.resetNormalizedPose(); vrm.scene.updateMatrixWorld(true);
  const toRig: Record<string, string> = Object.fromEntries(Object.entries(MIXAMO).map(([k, v]) => [v, k]));
  const nodeBone = new Map<string, string>(); // normalized node name -> humanoid bone
  for (const bone of Object.values(MIXAMO)) { const n = h.getNormalizedBoneNode(bone as any); if (n) nodeBone.set(n.name, bone); }
  const quats = new Map<string, THREE.QuaternionKeyframeTrack>(); // bone -> its local-delta track
  const rest: THREE.KeyframeTrack[] = [];
  for (const t of tracks) {
    const [node, prop] = t.name.split('.'); const bone = nodeBone.get(node);
    if (bone && prop === 'quaternion' && t instanceof THREE.QuaternionKeyframeTrack) quats.set(bone, t); else rest.push(t);
  }
  if (!quats.size) return tracks;
  let times: ArrayLike<number> = new Float32Array();
  for (const t of quats.values()) if (t.times.length > times.length) times = t.times;
  // mapped parent (humanoid) and the child that sets each bone's direction, as mixamo.gd chooses it
  const parentOf = (bone: string) => { let n = h.getNormalizedBoneNode(bone as any)?.parent; while (n && !nodeBone.has(n.name)) n = n.parent; return n ? nodeBone.get(n.name)! : null; };
  const bones = [...quats.keys()];
  const depth = (b: string) => { let d = 0, p = parentOf(b); while (p) { d++; p = parentOf(p); } return d; };
  bones.sort((a, b) => depth(a) - depth(b));
  const rank = (b: string) => /MiddleProximal/.test(b) ? 0 : /^spine$/.test(b) ? 1 : /neck/.test(b) ? 2 : 3;
  const calib = new Map<string, THREE.Quaternion>(), a = new THREE.Vector3(), b2 = new THREE.Vector3(), c = new THREE.Vector3(), d = new THREE.Vector3();
  for (const bone of bones) {
    const child = bones.filter(x => parentOf(x) === bone).sort((x, y) => rank(x) - rank(y))[0];
    const src = asset.getObjectByName(toRig[bone]), srcChild = child && asset.getObjectByName(toRig[child]);
    if (!child || !src || !srcChild) continue;
    h.getNormalizedBoneNode(bone as any)!.getWorldPosition(a); h.getNormalizedBoneNode(child as any)!.getWorldPosition(b2);
    src.getWorldPosition(c); srcChild.getWorldPosition(d);
    const her = b2.sub(a), theirs = d.sub(c);
    if (her.lengthSq() < 1e-10 || theirs.lengthSq() < 1e-10) continue;
    calib.set(bone, new THREE.Quaternion().setFromUnitVectors(her.normalize(), theirs.normalize()));
  }
  const interp = new Map([...quats].map(([k, t]) => [k, new THREE.QuaternionLinearInterpolant(t.times, t.values, 4, new Float32Array(4))]));
  const out = new Map(bones.map(bn => [bn, new Float32Array(times.length * 4)]));
  const delta = new Map<string, THREE.Quaternion>(), world = new Map<string, THREE.Quaternion>(), q = new THREE.Quaternion();
  Array.from(times).forEach((t, f) => {
    for (const bone of bones) {
      const local = q.fromArray(interp.get(bone)!.evaluate(t) as ArrayLike<number> as number[]).clone();
      const p = parentOf(bone);
      const D = p && delta.has(p) ? delta.get(p)!.clone().multiply(local) : local; // the take's world change
      delta.set(bone, D);
      const W = D.clone().multiply(calib.get(bone) ?? new THREE.Quaternion());
      world.set(bone, W);
      const L = p && world.has(p) ? world.get(p)!.clone().invert().multiply(W) : W;
      L.normalize().toArray(out.get(bone)!, f * 4);
    }
  });
  return [...rest, ...bones.map(bn => new THREE.QuaternionKeyframeTrack(`${h.getNormalizedBoneNode(bn as any)!.name}.quaternion`, Array.from(times), Array.from(out.get(bn)!)))];
}

/** The scarf fix from raphael.gd `_fix_alpha`: its Blender shader is unlit (texture -> emission, alpha
 *  from the texture), which glTF exports as a black base colour plus an emissive texture with the alpha
 *  dropped, so its transparent fringe turns black. Rebuild such materials as an unlit texture cut at
 *  its alpha (the same 0.4 threshold, both sides). Returns the names it fixed. */
/** GAA studio's "Studio" environment: a dim room with three bright panels and a soft top light. */
function studioEnvironment(renderer: THREE.WebGLRenderer): THREE.Texture {
  const scene = new THREE.Scene();
  const room = new THREE.Mesh(new THREE.BoxGeometry(20, 12, 20), new THREE.MeshBasicMaterial({ color: 0x2a2f36, side: THREE.BackSide }));
  room.position.set(0, 5, 0); scene.add(room);
  const panel = (x: number, y: number, z: number, w: number, h: number, v: number) => {
    const m = new THREE.Mesh(new THREE.PlaneGeometry(w, h), new THREE.MeshBasicMaterial({ color: new THREE.Color(v, v, v), side: THREE.DoubleSide }));
    m.position.set(x, y, z); m.lookAt(0, 1, 0); scene.add(m);
  };
  panel(4, 4, 4, 3, 4, 6); panel(-5, 3, 2, 2, 3, 2.5); panel(-2, 4, -5, 4, 1.5, 4); panel(0, 9, 0, 6, 6, 1.5);
  const pmrem = new THREE.PMREMGenerator(renderer);
  const tex = pmrem.fromScene(scene, 0.04).texture;
  pmrem.dispose();
  return tex;
}

/** The avatars' PBR materials as GAA's studio draws them: sharp textures at grazing angles, AO from the
 *  ORM map's R channel (the glTF exporter drops occlusion), and alpha-to-coverage on cut-out hair. */
function gameMaterials(root: THREE.Object3D, anisotropy: number) {
  root.traverse(o => {
    const mesh = o as THREE.Mesh;
    if (!mesh.isMesh) return;
    for (const m of (Array.isArray(mesh.material) ? mesh.material : [mesh.material]) as THREE.MeshStandardMaterial[]) {
      if (!m.isMeshStandardMaterial) continue;
      for (const t of [m.map, m.normalMap, m.roughnessMap, m.emissiveMap]) if (t) { t.anisotropy = anisotropy; t.needsUpdate = true; }
      if (m.roughnessMap && !m.aoMap) m.aoMap = m.roughnessMap;
      if (m.alphaTest > 0) m.alphaToCoverage = true;
      m.needsUpdate = true;
    }
  });
}

/** GAA's skin and hair shading for the avatars: models/avatars/<id>.shading.json (import_avatars.ps1) lists the
 *  persona's skin and hair materials from its studio.json; the LUT, shift and pore-detail maps sit in tex/. */
type MaterialDef = {
  recipe: string; color: number[]; normalMap?: string | null; normalScale?: number; alphaTest?: number;
  translucent?: number[]; subsurface?: number; detailNormalMap?: string | null; detailScale?: number[]; detailStrength?: number;
  skinLut?: { lutMap?: string | null; lutCurve?: number; translucentPower?: number; translucentCurve?: number };
  kajiya?: { shiftMap?: string | null; primaryShift: number; primaryNoise: number; primaryShrink: number; primaryColor?: number[];
    secondaryShift: number; secondaryNoise: number; secondaryShrink: number; secondaryColor?: number[] };
};
export type Shading = { json: string; asset: (rel: string) => string };

/** Skin and hair surfaces become MeshPhysicalMaterial copies with GAA's layers (skinLayers / hairLayers, ported
 *  from Game Asset Analysis studio/src/viewer.ts); the textures stay the VRM's. */
async function gaaShading(root: THREE.Object3D, shading: Shading, anisotropy: number) {
  let defs: Record<string, MaterialDef>;
  try { const r = await fetch(shading.json); if (!r.ok) return 0; defs = await r.json(); } catch { return 0; }
  const loader = new THREE.TextureLoader(), cache = new Map<string, Promise<THREE.Texture>>();
  const tex = (rel: string | null | undefined, data = false) => {
    if (!rel) return null;
    if (!cache.has(rel)) cache.set(rel, loader.loadAsync(shading.asset(rel)).then(t => {
      t.flipY = false; t.colorSpace = THREE.NoColorSpace; t.wrapS = t.wrapT = THREE.RepeatWrapping; t.anisotropy = anisotropy;
      if (data) clampData(t); else t.needsUpdate = true;
      return t;
    }));
    return cache.get(rel)!;
  };
  const built = new Map<THREE.Material, THREE.Material>();
  let n = 0;
  root.traverse(o => {
    const mesh = o as THREE.Mesh;
    if (!mesh.isMesh) return;
    const list = (Array.isArray(mesh.material) ? mesh.material : [mesh.material]).map(m0 => {
      const m = m0 as THREE.MeshStandardMaterial;
      if (!built.has(m)) {
        const def = m.isMeshStandardMaterial ? defs[m.name.replace(/\.\d{3}$/, '')] : undefined;
        let out: THREE.Material = m;
        if (def && (def.recipe === 'skin' || (def.recipe === 'hair' && def.kajiya))) {
          const p = new THREE.MeshPhysicalMaterial();
          THREE.MeshStandardMaterial.prototype.copy.call(p, m);
          p.name = m.name;
          const d = { ...def, normalMap: m.normalMap ? def.normalMap : null };
          if (def.recipe === 'skin') {
            const lut = def.skinLut?.lutMap && m.roughnessMap ? tex(def.skinLut.lutMap, true) : null;
            skinLayers(p, d, tex(def.detailNormalMap), lut);
          } else {
            p.side = THREE.DoubleSide; p.alphaToCoverage = p.alphaTest > 0;
            hairLayers(p, d, tex(def.kajiya!.shiftMap));
          }
          out = p; n++;
        }
        built.set(m, out);
      }
      return built.get(m)!;
    });
    mesh.material = Array.isArray(mesh.material) ? list : list[0];
  });
  return n;
}

/** Unity Color properties reach the shader converted to linear (the game renders in linear space). */
function linearOf(c: number[]) {
  const k = new THREE.Color().setRGB(c[0] ?? 1, c[1] ?? 1, c[2] ?? 1, THREE.SRGBColorSpace);
  return new THREE.Vector3(k.r, k.g, k.b);
}

/** Data textures (LUTs): clamp, no mipmaps between rows. */
function clampData(t: THREE.Texture) {
  t.wrapS = t.wrapT = THREE.ClampToEdgeWrapping; t.generateMipmaps = false; t.minFilter = THREE.LinearFilter; t.needsUpdate = true;
}

const LAMBERT_DIFFUSE = 'reflectedLight.directDiffuse += irradiance * BRDF_Lambert( material.diffuseColor );';

/** Skin: tiled pore detail normal (whiteout blend), plus either the game's pre-integrated LUT (P-33) or, for
 *  libraries without one, a wrapped-diffuse subsurface tint toward _TranslucentColor. */
function skinLayers(p: THREE.MeshStandardMaterial, def: MaterialDef, detail: Promise<THREE.Texture> | null, lut: Promise<THREE.Texture> | null) {
  const s = def.skinLut;
  const uniforms = {
    detailNormalMap: { value: null as THREE.Texture | null },
    detailScale: { value: new THREE.Vector2(...((def.detailScale ?? [1, 1]) as [number, number])) },
    detailStrength: { value: def.detailStrength ?? 0.4 },
    // fallback: the game's _TranslucentColor is pure red; mixed toward a warm skin tone so silhouettes don't get a red rim
    sssColor: { value: new THREE.Color(...((def.translucent ?? [0.66, 0, 0]) as [number, number, number])).lerp(new THREE.Color(1.0, 0.72, 0.6), 0.6) },
    sssStrength: { value: Math.min(1, (def.subsurface ?? 0.12) * 2) },
    skinLut: { value: null as THREE.Texture | null },
    lutCurve: { value: s?.lutCurve ?? 1 },
    transColor: { value: linearOf(def.translucent ?? [0.66, 0, 0]) },  // Unity Color property: sRGB -> linear in a linear project
    transPower: { value: s?.translucentPower ?? 1 },
    transCurve: { value: s?.translucentCurve ?? 1 },
  };
  detail?.then(t => { uniforms.detailNormalMap.value = t; });
  lut?.then(t => { uniforms.skinLut.value = t; });
  p.customProgramCacheKey = () => `gaa-skin-${detail ? 1 : 0}-${lut ? 1 : 0}`;
  p.onBeforeCompile = shader => {
    Object.assign(shader.uniforms, uniforms);
    const head = 'uniform sampler2D detailNormalMap; uniform vec2 detailScale; uniform float detailStrength; uniform vec3 sssColor; uniform float sssStrength;\n'
      + 'uniform sampler2D skinLut; uniform float lutCurve; uniform vec3 transColor; uniform float transPower; uniform float transCurve;\n'
      + 'vec3 gaaBaseN; float gaaCurv;\n';
    let frag = shader.fragmentShader.replace('#include <common>', '#include <common>\n' + head);
    // the game takes N.L for the LUT from the bump normal alone and uses bump+detail for specular/fresnel
    frag = frag.replace('#include <normal_fragment_maps>', THREE.ShaderChunk.normal_fragment_maps.replace('mapN.xy *= normalScale;',
      'mapN.xy *= normalScale;\n\tgaaBaseN = normalize( tbn * mapN );' + (detail
        ? '\n\tvec3 detN = texture2D( detailNormalMap, vNormalMapUv * detailScale ).xyz * 2.0 - 1.0;\n\tdetN.xy *= detailStrength;\n\tmapN = normalize( vec3( mapN.xy + detN.xy, mapN.z * detN.z ) );'
        : '')) + '\n\t#ifndef USE_NORMALMAP_TANGENTSPACE\n\tgaaBaseN = normal;\n\t#endif');
    if (lut) {
      // MGAC.a curvature rides in the ORM map's alpha (gaa/studio.py Textures.orm)
      frag = frag.replace('#include <roughnessmap_fragment>', '#include <roughnessmap_fragment>\n\tgaaCurv = texture2D( roughnessMap, vRoughnessMapUv ).a;');
      // P-33: direct = C * LUT(N.L*.5+.5, curv*lutCurve) * (diffuse + fresnel translucency); /PI keeps three's light units
      frag = frag.replace('#include <lights_physical_pars_fragment>', THREE.ShaderChunk.lights_physical_pars_fragment.replace(LAMBERT_DIFFUSE,
        'float nlB = dot( gaaBaseN, directLight.direction );\n'
        + '\tvec3 lutC = texture2D( skinLut, vec2( nlB * 0.5 + 0.5, gaaCurv * lutCurve ) ).rgb;\n'
        + '\tfloat omv = 1.0 - saturate( dot( geometryNormal, geometryViewDir ) );\n'
        + '\tfloat fres = omv <= 0.0 ? 0.04 : pow( omv, transPower ) * 0.96 + 0.04;\n'
        + '\tvec3 trans = fres * transColor * ( gaaCurv * transCurve );\n'
        + '\treflectedLight.directDiffuse += directLight.color * lutC * ( material.diffuseColor + trans ) * RECIPROCAL_PI;'));
    } else {
      frag = frag.replace('#include <lights_physical_pars_fragment>', THREE.ShaderChunk.lights_physical_pars_fragment.replace(
        'vec3 irradiance = dotNL * directLight.color;',
        'vec3 irradiance = dotNL * directLight.color;\n\tfloat wrapNL = saturate( ( dot( geometryNormal, directLight.direction ) + 0.5 ) / 1.5 );\n\treflectedLight.directDiffuse += max( wrapNL - dotNL, 0.0 ) * directLight.color * sssColor * material.diffuseColor * sssStrength;'));
    }
    shader.fragmentShader = frag;
  };
}

/** Hair: the game's Kajiya-Kay dual lobe (P-33) in place of three's GGX for direct light, and the same lobe
 *  evaluated with L = V (scaled by the diffuse irradiance) in place of the environment specular. */
function hairLayers(p: THREE.MeshStandardMaterial, def: MaterialDef, shift: Promise<THREE.Texture> | null) {
  const k = def.kajiya!;
  const col = (c: number[] | undefined) => linearOf(c ?? [1, 1, 1]);  // Unity Color: sRGB -> linear
  const uniforms = {
    kkShift: { value: null as THREE.Texture | null },
    kkP: { value: new THREE.Vector3(k.primaryShift, k.primaryNoise, k.primaryShrink * k.primaryShrink) },
    kkS: { value: new THREE.Vector3(k.secondaryShift, k.secondaryNoise, k.secondaryShrink * k.secondaryShrink) },
    kkPC: { value: col(k.primaryColor) }, kkSC: { value: col(k.secondaryColor) },
  };
  shift?.then(t => { uniforms.kkShift.value = t; });
  if (p instanceof THREE.MeshPhysicalMaterial && !p.normalMap && !def.normalMap) p.anisotropy = Math.max(p.anisotropy, 0.01);  // keeps a tbn
  p.customProgramCacheKey = () => `gaa-hair-${shift ? 1 : 0}`;
  p.onBeforeCompile = shader => {
    Object.assign(shader.uniforms, uniforms);
    const head = 'uniform sampler2D kkShift; uniform vec3 kkP; uniform vec3 kkS; uniform vec3 kkPC; uniform vec3 kkSC;\n'
      + 'vec3 gaaB; float gaaNoise;\n'
      + 'float kkLobe( vec3 B, vec3 H, float e ) { float bh = dot( B, H ); float s = max( sqrt( max( 1.0 - bh * bh, 0.0 ) ), 1e-4 );\n'
      + '  float g = saturate( ( bh + 1.0 ) * 0.5 ); return g * g * ( 3.0 - 2.0 * g ) * pow( s, e ); }\n'
      + 'vec3 kkSpec( vec3 N, vec3 L, vec3 V, vec3 alb ) { vec3 H = normalize( L + V ); float n = gaaNoise - 0.5;\n'
      + '  vec3 b1 = normalize( gaaB + N * ( n * kkP.y + kkP.x ) ); vec3 b2 = normalize( gaaB + N * ( n * kkS.y + kkS.x ) );\n'
      + '  return ( 1.0 - alb * 0.954 ) * 0.5 * ( kkLobe( b1, H, kkP.z ) * kkPC + kkLobe( b2, H, kkS.z ) * kkSC ); }\n';
    let frag = shader.fragmentShader.replace('#include <common>', '#include <common>\n' + head);
    // strand = Unity's bitangent cross(N, T) * w; glTF flips V, so three's bitangent points the other way
    frag = frag.replace('#include <normal_fragment_maps>', '#include <normal_fragment_maps>\n\tgaaB = -normalize( tbn[ 1 ] );\n'
      + (shift ? '\t#ifdef USE_MAP\n\tgaaNoise = texture2D( kkShift, vMapUv ).r;\n\t#else\n\tgaaNoise = 0.5;\n\t#endif' : '\tgaaNoise = 0.5;'));
    const pars = THREE.ShaderChunk.lights_physical_pars_fragment
      .replace('reflectedLight.directSpecular += irradiance * BRDF_GGX( directLight.direction, geometryViewDir, geometryNormal, material );',
        'float kkNL = saturate( dot( geometryNormal, directLight.direction ) );\n'
        + '\treflectedLight.directSpecular += directLight.color * kkNL * kkSpec( geometryNormal, directLight.direction, geometryViewDir, material.diffuseColor ) * RECIPROCAL_PI;')
      .replace(LAMBERT_DIFFUSE,
        'float kkWrap = mix( kkNL, 1.0 - abs( dot( gaaB, directLight.direction ) ), 0.33 );\n'
        + '\treflectedLight.directDiffuse += directLight.color * material.diffuseColor * 0.954 * kkWrap * RECIPROCAL_PI;')
      .replace('reflectedLight.indirectSpecular += singleScattering * radiance;',
        'reflectedLight.indirectSpecular += irradiance * saturate( dot( geometryNormal, geometryViewDir ) ) * kkSpec( geometryNormal, geometryViewDir, geometryViewDir, material.diffuseColor ) * RECIPROCAL_PI;');
    frag = frag.replace('#include <lights_physical_pars_fragment>', pars);
    shader.fragmentShader = frag;
  };
}


function fixAlpha(root: THREE.Object3D): string[] {
  const fixed: string[] = [];
  root.traverse(o => {
    const mesh = o as THREE.Mesh;
    if (!mesh.isMesh) return;
    const mats = Array.isArray(mesh.material) ? mesh.material : [mesh.material];
    const out = mats.map(m => {
      const mat = m as THREE.Material & { map?: THREE.Texture | null; emissiveMap?: THREE.Texture | null; color?: THREE.Color };
      const black = !mat.color || Math.max(mat.color.r, mat.color.g, mat.color.b) <= 0.01;
      if (mat.map || !mat.emissiveMap || !black) return m;
      fixed.push(mat.name);
      return new THREE.MeshBasicMaterial({ name: mat.name, map: mat.emissiveMap, alphaTest: 0.4, side: THREE.DoubleSide });
    });
    mesh.material = Array.isArray(mesh.material) ? out : out[0];
  });
  return fixed;
}

/** raphael.gd `_fit_shoulders`: on rigs whose shoulder joints sit in front of the spine (the
 *  short-sleeved Rimuru, ~4 cm) every clip plays with her shoulders rolled forward and her hands in
 *  her legs. Each Shoulder turns about the vertical until the UpperArm joint is in line with the Neck,
 *  and each UpperArm swings ARM_PITCH back; rigs already in line (the VRoid models) get nothing.
 *  Turns are in the rig's own space (the hips' parent), applied after the mixer each frame. */
const ARM_PITCH = 6; // degrees, as raphael.gd
type Turn = { node: THREE.Object3D; turn: THREE.Quaternion; base: THREE.Quaternion; applied: THREE.Quaternion };
function fitShoulders(vrm: VRM): { root: THREE.Object3D; turns: Turn[] } | null {
  const h = vrm.humanoid, hips = h.getNormalizedBoneNode('hips'), neck = h.getNormalizedBoneNode('neck');
  const root = hips?.parent;
  if (!root || !neck) return null;
  root.updateWorldMatrix(true, true);
  const at = (o: THREE.Object3D) => root.worldToLocal(o.getWorldPosition(new THREE.Vector3()));
  const neckZ = at(neck).z, turns: Turn[] = [];
  for (const side of ['left', 'right'] as const) {
    const sh = h.getNormalizedBoneNode(`${side}Shoulder`), arm = h.getNormalizedBoneNode(`${side}UpperArm`);
    if (!sh || !arm) continue;
    const s = at(sh), v = at(arm).sub(s), r = Math.hypot(v.x, v.z), zt = neckZ - s.z;
    if (r < 0.01 || Math.abs(zt) >= r) continue;
    // rotating (x, z) by a about +Y gives z' = r sin(psi - a)
    const psi = Math.atan2(v.z, v.x), target = v.x > 0 ? Math.asin(zt / r) : Math.PI - Math.asin(zt / r);
    let a = THREE.MathUtils.euclideanModulo(psi - target + Math.PI, 2 * Math.PI) - Math.PI;
    if (Math.abs(a) < THREE.MathUtils.degToRad(2)) continue;
    a = THREE.MathUtils.clamp(a, -THREE.MathUtils.degToRad(25), THREE.MathUtils.degToRad(25));
    const fwd = Math.sign(s.z - neckZ);
    const mk = (node: THREE.Object3D, turn: THREE.Quaternion): Turn => ({ node, turn, base: node.quaternion.clone(), applied: new THREE.Quaternion(NaN, NaN, NaN, NaN) });
    turns.push(mk(sh, new THREE.Quaternion().setFromAxisAngle(new THREE.Vector3(0, 1, 0), a)));
    turns.push(mk(arm, new THREE.Quaternion().setFromAxisAngle(new THREE.Vector3(1, 0, 0), fwd * THREE.MathUtils.degToRad(ARM_PITCH))));
  }
  return turns.length ? { root, turns } : null;
}
const _rootQ = new THREE.Quaternion(), _parentQ = new THREE.Quaternion();
function applyShoulders(fit: { root: THREE.Object3D; turns: Turn[] }) {
  fit.root.getWorldQuaternion(_rootQ).invert();
  for (const t of fit.turns) { // parents first (shoulder, then its arm)
    // a bone no clip drives keeps last frame's corrected value: start again from its own
    if (t.node.quaternion.equals(t.applied)) t.node.quaternion.copy(t.base); else t.base.copy(t.node.quaternion);
    t.node.parent!.getWorldQuaternion(_parentQ).premultiply(_rootQ); // parent in rig space
    t.node.quaternion.premultiply(t.turn.clone().premultiply(_parentQ.clone().invert()).multiply(_parentQ));
    t.applied.copy(t.node.quaternion);
  }
}

/** The 3D preview's MSAA samples (0 = off), kept in this computer's page storage (the Character tab
 *  sets it; the Animations tab uses it too). */
export function msaaSetting(): number {
  try { const n = Number(localStorage.getItem('rs-msaa') ?? '4'); return [0, 2, 4, 8].includes(n) ? n : 4; } catch { return 4; }
}
export function saveMsaa(n: number) { try { localStorage.setItem('rs-msaa', String(n)); } catch { /* storage off: this session only */ } }

export class VrmViewer {
  readonly renderer: THREE.WebGLRenderer;
  readonly scene = new THREE.Scene();
  readonly camera = new THREE.PerspectiveCamera(48, 1, 0.01, 200);
  readonly controls: OrbitControls;
  readonly grid = new THREE.GridHelper(8, 32, 0x738da2, 0x34495b);
  private vrm: VRM | null = null;
  private shoulders: ReturnType<typeof fitShoulders> = null;
  /** Materials fixAlpha rebuilt in the loaded model (logged by the caller). */
  fixed: string[] = [];
  private url = '';
  private mixer: THREE.AnimationMixer | null = null;
  private clips: THREE.AnimationClip[] = [];
  private loops = true;
  private vary = true;
  private lifts: number[] = [];
  private playing = -1;
  private generation = 0;
  private yaw = 0;
  private readonly clock = new THREE.Clock();
  private readonly observer: ResizeObserver;
  /** Every frame (the gizmo follows the camera). */
  onFrame?: () => void;
  // MSAA: WebGL's own antialias is only on/off, so the scene is drawn into a multisampled target with
  // the chosen sample count, then copied to the canvas (where the sRGB output conversion happens)
  private msaa = 0;
  private target: THREE.WebGLRenderTarget | null = null;
  private readonly blitScene = new THREE.Scene();
  private readonly blitCamera = new THREE.OrthographicCamera(-1, 1, 1, -1, 0, 1);
  private readonly blitQuad = new THREE.Mesh(new THREE.PlaneGeometry(2, 2), new THREE.MeshBasicMaterial({ toneMapped: false, depthTest: false }));
  // Lights: her toon look (hemisphere + key) or, for the game avatars' PBR materials, GAA studio's "Studio"
  // preset (procedural studio environment, key/fill/rim, neutral tone mapping), so they look as they do there.
  private readonly hemi = new THREE.HemisphereLight(0xffffff, 0x34495b, 1.6);
  private readonly key = new THREE.DirectionalLight(0xffffff, 1.6);
  private readonly fill = new THREE.DirectionalLight(0xffffff, 0.5);
  private readonly rim = new THREE.DirectionalLight(0xbfd6ff, 1.4);
  private studioEnv: THREE.Texture | null = null;

  constructor(private readonly host: HTMLElement) {
    this.renderer = new THREE.WebGLRenderer({ antialias: false, alpha: false });
    this.blitScene.add(this.blitQuad);
    this.renderer.setPixelRatio(Math.min(devicePixelRatio, 1.5));
    this.renderer.setClearColor(0x1c2936);
    this.renderer.outputColorSpace = THREE.SRGBColorSpace;
    host.appendChild(this.renderer.domElement);
    this.camera.position.set(0.9, 1.2, 2.6);
    this.controls = new OrbitControls(this.camera, this.renderer.domElement);
    this.controls.enableDamping = true;
    this.controls.target.set(0, 0.75, 0);
    this.controls.mouseButtons = { LEFT: THREE.MOUSE.ROTATE, MIDDLE: THREE.MOUSE.ROTATE, RIGHT: THREE.MOUSE.PAN };
    this.scene.add(this.grid, this.hemi, this.key, this.fill, this.rim);
    this.setLook(false);
    this.observer = new ResizeObserver(() => this.resize());
    this.observer.observe(host);
    this.resize();
    this.setMsaa(msaaSetting());
    // a steady 30 fps (Saber, 2026-11-18: the 3D view capped at 30, the page itself stays at full rate;
    // measured 68 % of a core at 60). Frames come from rAF; every other one is skipped, on time.
    let due = 0;
    this.renderer.setAnimationLoop(now => {
      if (now < due) return;
      due = now + FRAME_MS;
      const dt = Math.min(this.clock.getDelta(), 0.1);
      this.mixer?.update(dt);
      if (this.shoulders) applyShoulders(this.shoulders);
      this.vrm?.update(dt);
      this.controls.update();
      if (this.target) {
        this.renderer.setRenderTarget(this.target);
        this.renderer.render(this.scene, this.camera);
        this.renderer.setRenderTarget(null);
        this.renderer.render(this.blitScene, this.blitCamera);
      } else {
        this.renderer.render(this.scene, this.camera);
      }
      this.onFrame?.();
    });
  }

  private resize() {
    const w = Math.max(1, this.host.clientWidth), h = Math.max(1, this.host.clientHeight);
    this.renderer.setSize(w, h, false);
    this.camera.aspect = w / h; this.camera.updateProjectionMatrix();
    const px = this.renderer.getDrawingBufferSize(new THREE.Vector2());
    this.target?.setSize(px.x, px.y);
  }

  /** `pbr`: GAA studio's "Studio" lighting for the avatars' PBR materials; else her toon (MToon) lighting. */
  private setLook(pbr: boolean) {
    const dir = (az: number, el: number) => {
      const a = THREE.MathUtils.degToRad(az), e = THREE.MathUtils.degToRad(el);
      return new THREE.Vector3(Math.sin(a) * Math.cos(e) * 5, Math.sin(e) * 5 + 0.9, Math.cos(a) * Math.cos(e) * 5);
    };
    if (pbr) {
      this.studioEnv ??= studioEnvironment(this.renderer);
      this.scene.environment = this.studioEnv; this.scene.environmentIntensity = 0.6;
      this.renderer.toneMapping = THREE.NeutralToneMapping; this.renderer.toneMappingExposure = 1.0;
      this.hemi.intensity = 0.25;
      this.key.position.copy(dir(35, 38)); this.key.intensity = 2.4; this.key.color.setRGB(1, 0.93, 0.87);   // 5600 K
      this.fill.position.copy(dir(-75, 15)); this.fill.intensity = 0.5;
      this.rim.position.copy(dir(195, 35)); this.rim.intensity = 1.4; this.rim.color.setRGB(0.95, 0.95, 1);  // 7000 K
    } else {
      this.scene.environment = null;
      this.renderer.toneMapping = THREE.NoToneMapping;
      this.hemi.intensity = 1.6;
      this.key.position.set(1, 2, 2); this.key.intensity = 1.6; this.key.color.setRGB(1, 1, 1);
      this.fill.intensity = 0; this.rim.intensity = 0;
    }
    // with MSAA the scene goes to a target first, and three tone-maps only on the way to the screen
    const blit = this.blitQuad.material as THREE.MeshBasicMaterial;
    blit.toneMapped = pbr; blit.needsUpdate = true;
  }

  /** MSAA samples: 0 (off), 2, 4 or 8 (clamped to what the GPU allows). Returns what's used. */
  setMsaa(n: number): number {
    const samples = Math.min(n, this.renderer.capabilities.maxSamples);
    if (samples === this.msaa && (samples === 0) === !this.target) return samples;
    this.target?.dispose(); this.target = null;
    this.msaa = samples;
    if (samples > 0) {
      const px = this.renderer.getDrawingBufferSize(new THREE.Vector2());
      this.target = new THREE.WebGLRenderTarget(px.x, px.y, { samples, type: THREE.HalfFloatType });
      (this.blitQuad.material as THREE.MeshBasicMaterial).map = this.target.texture;
      (this.blitQuad.material as THREE.MeshBasicMaterial).needsUpdate = true;
    }
    return samples;
  }

  /** Load a VRM (an asset URL); the same URL keeps the loaded one. Resolves to her height in metres. */
  /** `avatar`: a game rig (models/avatars): no shoulder fit, and takes play calibrated (mixamo.gd `align`). */
  private avatar = false;
  async load(url: string, avatar = false, shading?: Shading): Promise<number> {
    if (url === this.url && this.vrm) return this.height();
    const gen = ++this.generation;
    const loader = new GLTFLoader();
    loader.register(parser => new VRMLoaderPlugin(parser));
    const gltf = await loader.loadAsync(url);
    if (gen !== this.generation) return 0;
    const vrm = gltf.userData.vrm as VRM;
    VRMUtils.removeUnnecessaryVertices(gltf.scene);
    VRMUtils.combineSkeletons(gltf.scene);
    VRMUtils.rotateVRM0(vrm); // VRM 0.x faces -Z: turn her to face the camera like VRM 1.0
    this.fixed = fixAlpha(vrm.scene);
    const rest = new Map<string, [THREE.Quaternion, THREE.Vector3]>();
    vrm.scene.traverse(o => { if ((o as THREE.Bone).isBone) rest.set(o.name, [o.quaternion.clone(), o.position.clone()]); });
    restOf.set(vrm, rest);
    this.unload();
    this.vrm = vrm; this.url = url;
    this.avatar = avatar;
    this.shoulders = avatar ? null : fitShoulders(vrm);
    this.setLook(avatar);
    if (avatar) gameMaterials(vrm.scene, this.renderer.capabilities.getMaxAnisotropy());
    if (shading) await gaaShading(vrm.scene, shading, this.renderer.capabilities.getMaxAnisotropy());
    if (gen !== this.generation) return 0;
    vrm.scene.traverse(o => { o.frustumCulled = false; });
    this.scene.add(vrm.scene);
    this.setYaw(this.yaw);
    this.frame();
    return this.height();
  }

  private unload() {
    this.mixer?.stopAllAction(); this.mixer = null; this.clips = []; this.playing = -1;
    if (this.vrm) { this.scene.remove(this.vrm.scene); VRMUtils.deepDispose(this.vrm.scene); }
    this.vrm = null; this.url = ''; this.shoulders = null;
  }

  height(): number {
    if (!this.vrm) return 0;
    return new THREE.Box3().setFromObject(this.vrm.scene).getSize(new THREE.Vector3()).y;
  }

  /** Play a slot's takes (empty: her rest pose); a new random take each loop when `vary`. */
  async play(takes: Take[], loops: boolean, vary: boolean): Promise<string[]> {
    const vrm = this.vrm; if (!vrm) return [];
    const gen = ++this.generation;
    const failed: string[] = [];
    const clips: THREE.AnimationClip[] = [], lifts: number[] = [];
    for (const t of takes) {
      try { clips.push(await retarget(t, vrm, this.avatar)); lifts.push(t.lift ?? 0); }
      catch (e) { failed.push(`${t.name}: ${String(e)}`); }
    }
    if (gen !== this.generation || vrm !== this.vrm) return failed;
    this.mixer?.stopAllAction();
    vrm.humanoid.resetNormalizedPose();
    this.mixer = new THREE.AnimationMixer(vrm.scene);
    this.clips = clips; this.lifts = lifts; this.loops = loops; this.vary = vary;
    this.mixer.addEventListener('finished', () => this.next());
    this.mixer.addEventListener('loop', () => { if (this.vary && this.clips.length > 1) this.next(); });
    this.start(clips.length ? Math.floor(Math.random() * clips.length) : -1);
    return failed;
  }

  private next() {
    if (!this.loops && this.clips.length <= 1) return; // played once: hold the last frame
    this.start(this.clips.length > 1 ? (this.playing + 1 + Math.floor(Math.random() * (this.clips.length - 1))) % this.clips.length : this.playing);
  }

  private start(i: number) {
    if (!this.mixer || !this.vrm) return;
    this.mixer.stopAllAction();
    this.playing = i;
    this.vrm.scene.position.y = i >= 0 ? this.lifts[i] : 0;
    if (i < 0) return;
    const action = this.mixer.clipAction(this.clips[i]);
    action.setLoop(this.loops && !(this.vary && this.clips.length > 1) ? THREE.LoopRepeat : this.loops ? THREE.LoopRepeat : THREE.LoopOnce, Infinity);
    action.clampWhenFinished = true;
    action.reset().play();
  }

  /** Hold a VRM expression (neutral, happy, angry, sad, relaxed, surprised), the others off. */
  expression(name: string) {
    const m = this.vrm?.expressionManager; if (!m) return;
    for (const e of ['happy', 'angry', 'sad', 'relaxed', 'surprised', 'neutral']) m.setValue(e, e === name ? 1 : 0);
  }

  setYaw(deg: number) { this.yaw = deg; if (this.vrm) this.vrm.scene.rotation.y = THREE.MathUtils.degToRad(deg) + (this.vrm.meta?.metaVersion === '0' ? Math.PI : 0); }
  setGrid(on: boolean) { this.grid.visible = on; }

  /** Her whole height in view, from a little to her right, as the Godot studio view framed her. */
  frame() {
    const h = this.height() || 1.5;
    const target = new THREE.Vector3(0, h * 0.5, 0);
    const half = THREE.MathUtils.degToRad(this.camera.fov) / 2;
    const halfH = Math.atan(Math.tan(half) * this.camera.aspect);
    const dist = (h * 0.62) / Math.sin(Math.min(half, halfH));
    const dir = new THREE.Vector3(Math.sin(THREE.MathUtils.degToRad(25)), Math.sin(THREE.MathUtils.degToRad(8)), Math.cos(THREE.MathUtils.degToRad(25))).normalize();
    this.controls.target.copy(target);
    this.camera.position.copy(target).addScaledVector(dir, dist);
    this.controls.update();
  }

  /** The gizmo's axes as seen by the camera (Splat's projectedAxes, Y up). */
  orientation() {
    const inverse = this.camera.quaternion.clone().invert();
    const axes: Record<Axis, THREE.Vector3> = { x: new THREE.Vector3(1, 0, 0), y: new THREE.Vector3(0, 1, 0), z: new THREE.Vector3(0, 0, 1) };
    return (['x', 'y', 'z'] as const).flatMap(axis => ([1, -1] as const).map(sign => {
      const d = axes[axis].clone().multiplyScalar(sign).applyQuaternion(inverse);
      return { axis, sign, x: 54 + d.x * 36, y: 54 - d.y * 36, depth: d.z };
    }));
  }

  /** Look along an axis (a gizmo click). */
  view(axis: Axis, sign: number) {
    const d = this.camera.position.distanceTo(this.controls.target);
    const dir = axis === 'x' ? new THREE.Vector3(sign, 0, 0) : axis === 'y' ? new THREE.Vector3(0, sign, 0.0001) : new THREE.Vector3(0, 0, sign);
    this.camera.position.copy(this.controls.target).addScaledVector(dir, d);
    this.controls.update();
  }

  dispose() {
    this.target?.dispose();
    this.renderer.setAnimationLoop(null); this.observer.disconnect(); this.unload(); this.controls.dispose();
    this.renderer.dispose(); this.renderer.domElement.remove();
  }
}
