/* Ambient occlusion: soft shadows where light hardly gets in, such as inner corners, holes and the gaps between parts.
   Before each picture, a pass finds how far away every point is, a second one how much its surroundings cover it, and a
   third one smooths that. The surfaces then read the result while they are drawn, so lines and their borders stay clean. */
import {
  DepthStencilFormat, DepthTexture, DoubleSide, FloatType, Matrix4, Mesh, MeshBasicMaterial, NearestFilter, OrthographicCamera,
  PlaneGeometry, RGFormat, Scene, ShaderMaterial, UnsignedInt248Type, Vector2, WebGLRenderTarget,
} from "./vendor/three.js";

export const LINES = 1; // the layer of what neither gets shadows nor casts them
const REACH = 0.32, FARTHEST = 0.13; // how far the surroundings count: as a share of half the height, and of the model's size
const SAMPLES = 16; // for each point; 4 x 4 neighbours look in different directions, and are then smoothed
const POWER = 1.6; // at 100%
const FADE = 220; // ms
const SLOW = 45, OFTEN = 5; // a computer is slow if this many pictures in a row take that many ms each
const REST = 180; // ms without movement, after which a slow one draws the shadows again

/* When to draw the shadows and how strong. They fade in and out. On a slow computer they are left out while the model moves. */
export class Pace {
  constructor() { this.reset(); }

  reset() {
    this.strength = 0;
    this.late = 0;
    this.isSlow = false;
    this.place = "";
    this.movedAt = this.last = undefined;
  }

  /* `waited`: ms from the wish for a picture to its turn */
  measure(waited) {
    this.late = waited > SLOW ? this.late + 1 : 0;
    if (this.late >= OFTEN) this.isSlow = true;
  }

  /* `goal`: the wanted strength, `place`: where the camera is. Returns ms until the next picture is needed, or null */
  step(now, goal, place, still = false) {
    if (place !== this.place) this.movedAt = now;
    this.place = place;
    const rested = now - this.movedAt, passed = Math.min(50, now - (this.last ?? now));
    this.last = undefined;
    if (this.isSlow && rested < REST) {
      this.strength = 0;
      return goal ? REST - rested : null;
    }
    const step = still ? Infinity : passed / FADE;
    this.strength = goal > this.strength ? Math.min(goal, this.strength + step) : Math.max(goal, this.strength - step);
    if (this.strength === goal) return null;
    this.last = now;
    return 0;
  }
}

/* What the surfaces read */
const seen = { shade: { value: null }, shadeSize: { value: new Vector2(1, 1) }, shadeScale: { value: 1 }, shadeNear: { value: 0 }, shadePower: { value: 0 } };

/* Lets a material get the shadows. For onBeforeCompile */
export function shadowed(shader) {
  Object.assign(shader.uniforms, seen);
  shader.fragmentShader = shader.fragmentShader
    .replace("void main() {", `
      uniform highp sampler2D shade;
      uniform vec2 shadeSize;
      uniform float shadeScale, shadeNear, shadePower;
      // Of the four nearest points, those at the same depth count: the others belong to something in front or behind
      float shadow() {
        vec2 at = gl_FragCoord.xy * shadeScale - 0.5, part = fract(at);
        ivec2 low = ivec2(floor(at)), most = ivec2(shadeSize) - 1;
        float depth = vViewPosition.z - shadeNear, sum = 0.0, all = 0.0;
        for (int i = 0; i < 4; i++) {
          ivec2 step = ivec2(i & 1, i >> 1);
          vec2 found = texelFetch(shade, clamp(low + step, ivec2(0), most), 0).rg;
          vec2 near = mix(1.0 - part, part, vec2(step));
          float weight = (near.x * near.y + 0.01) / (0.0005 + abs(found.g - depth));
          sum += found.r * weight;
          all += weight;
        }
        return pow(sum / all, shadePower);
      }
      void main() {`)
    .replace("#include <opaque_fragment>", "if (shadePower > 0.0) outgoingLight *= shadow();\n#include <opaque_fragment>");
}

export class Occlusion {
  constructor() {
    const depth = { value: null }, first = { value: null }, back = { value: new Matrix4() }, reach = { value: 0 }, pixels = { value: 0 }, flat = { value: false };
    Object.assign(this, { depth, first, back, reach, pixels, flat });
    const pass = (uniforms, fragmentShader) => new ShaderMaterial({
      uniforms: { ...uniforms, size: seen.shadeSize, near: seen.shadeNear }, fragmentShader, depthTest: false, depthWrite: false,
      vertexShader: "void main() { gl_Position = vec4(position.xy, 0.0, 1.0); }",
    });
    this.find = pass({ depth, back, reach, pixels, isFlat: flat }, `
      uniform highp sampler2D depth;
      uniform mat4 back;
      uniform vec2 size;
      uniform float near, reach, pixels;
      uniform bool isFlat;
      vec3 place(ivec2 at) {
        vec4 p = back * vec4((vec2(at) + 0.5) / size * 2.0 - 1.0, texelFetch(depth, at, 0).r * 2.0 - 1.0, 1.0);
        return p.xyz / p.w;
      }
      vec3 along(ivec2 at, vec3 p, ivec2 way, ivec2 most) {
        vec3 a = place(max(at - way, ivec2(0))), b = place(min(at + way, most));
        float before = abs(place(max(at - 2 * way, ivec2(0))).z + p.z - 2.0 * a.z), after = abs(place(min(at + 2 * way, most)).z + p.z - 2.0 * b.z);
        if (any(lessThan(at - 2 * way, ivec2(0)))) before = 1e9;
        if (any(greaterThan(at + 2 * way, most))) after = 1e9;
        return before < after ? p - a : b - p;
      }
      void main() {
        ivec2 at = ivec2(gl_FragCoord.xy), most = ivec2(size) - 1;
        gl_FragColor = vec4(1.0, 9.0, 0.0, 1.0); // the background: far behind everything
        if (texelFetch(depth, at, 0).r == 1.0) return;
        vec3 p = place(at);
        // The way the surface faces, from those neighbours that lie on it: the next point goes on in the same direction
        vec3 dx = along(at, p, ivec2(1, 0), most), dy = along(at, p, ivec2(0, 1), most);
        vec3 n = normalize(cross(dx, dy));
        float wide = clamp(isFlat ? pixels : pixels / -p.z, 3.0, size.y * 0.3);
        float turn = float((at.x & 3) * 4 + (at.y & 3)) * 2.3999632, sum = 0.0;
        float start = (float(((at.x & 1) << 1 | (at.y & 1)) ^ ((at.x >> 1 & 1) * 3)) + 0.5) / 4.0;
        for (int i = 0; i < ${SAMPLES}; i++) {
          float far = (float(i) + start) / ${SAMPLES}.0, angle = float(i) * 2.3999632 + turn;
          ivec2 there = at + ivec2(round(vec2(cos(angle), sin(angle)) * max(far * wide, 1.0)));
          if (any(lessThan(there, ivec2(0))) || any(greaterThan(there, most)) || texelFetch(depth, there, 0).r == 1.0) continue;
          vec3 v = place(there) - p;
          float away = length(v) + 1e-9;
          // A flat angle does not count, or the facets of a round face would show
          sum += clamp((dot(v / away, n) - 0.12) / 0.88, 0.0, 1.0) * max(0.0, 1.0 - away * away / (reach * reach));
        }
        gl_FragColor = vec4(max(0.0, 1.0 - 2.4 * sum / ${SAMPLES}.0), -p.z - near, 0.0, 1.0);
      }`);
    // The 16 directions of 4 x 4 neighbours come together, but not across a step from one surface to another
    this.smooth = pass({ first, reach }, `
      uniform highp sampler2D first;
      uniform vec2 size;
      uniform float reach;
      float deep(ivec2 at) { return texelFetch(first, clamp(at, ivec2(0), ivec2(size) - 1), 0).g; }
      float slope(ivec2 at, float here, ivec2 way) {
        float a = deep(at - way), b = deep(at + way);
        return abs(deep(at - 2 * way) + here - 2.0 * a) < abs(deep(at + 2 * way) + here - 2.0 * b) ? here - a : b - here;
      }
      void main() {
        ivec2 at = ivec2(gl_FragCoord.xy), most = ivec2(size) - 1;
        float here = deep(at), sum = 0.0, all = 0.0;
        vec2 rise = vec2(slope(at, here, ivec2(1, 0)), slope(at, here, ivec2(0, 1)));
        for (int x = -2; x < 2; x++) for (int y = -2; y < 2; y++) {
          vec2 found = texelFetch(first, clamp(at + ivec2(x, y), ivec2(0), most), 0).rg;
          float off = abs(found.g - here - dot(rise, vec2(x, y))) / (reach * 0.08), weight = max(0.0, 1.0 - off);
          sum += found.r * weight;
          all += weight;
        }
        gl_FragColor = vec4(all > 0.0 ? sum / all : 1.0, here, 0.0, 1.0);
      }`);
    this.sheet = new Mesh(new PlaneGeometry(2, 2));
    this.sheet.frustumCulled = false;
    this.scene = new Scene().add(this.sheet);
    this.camera = new OrthographicCamera();
    this.plain = new MeshBasicMaterial({ side: DoubleSide, colorWrite: false, polygonOffset: true, polygonOffsetFactor: 1.5, polygonOffsetUnits: 4 });
  }

  /* One point for each pixel of the page, however fine the screen is */
  resize(wide, high) {
    for (const old of [this.shape, ...this.targets ?? []]) old?.dispose();
    this.shape?.depthTexture.dispose();
    this.shape = new WebGLRenderTarget(wide, high, { stencilBuffer: true, depthTexture: new DepthTexture(wide, high, UnsignedInt248Type) });
    this.shape.depthTexture.format = DepthStencilFormat;
    this.targets = [0, 1].map(() => new WebGLRenderTarget(wide, high, { format: RGFormat, type: FloatType, minFilter: NearestFilter, magFilter: NearestFilter, depthBuffer: false }));
    this.depth.value = this.shape.depthTexture;
    this.first.value = this.targets[0].texture;
    seen.shadeSize.value.set(wide, high);
  }

  /* `half`: half the height of the view where the model is, `planes`: what a section cuts off */
  prepare(renderer, scene, camera, { half, planes, strength }) {
    if (!renderer.extensions.has("EXT_color_buffer_float")) return Occlusion.none();
    const { width, height } = renderer.domElement, scale = 1 / Math.max(1, renderer.getPixelRatio());
    const wide = Math.max(1, Math.round(width * scale)), high = Math.max(1, Math.round(height * scale));
    if (this.shape?.width !== wide || this.shape.height !== high) this.resize(wide, high);
    this.reach.value = Math.min(REACH * half, FARTHEST);
    this.pixels.value = (this.reach.value * camera.projectionMatrix.elements[5] * high) / 2;
    this.flat.value = Boolean(camera.isOrthographicCamera);
    this.back.value.copy(camera.projectionMatrixInverse);
    this.plain.clippingPlanes = planes;
    seen.shadeNear.value = camera.near;
    seen.shadeScale.value = scale;
    seen.shadePower.value = 0;
    seen.shade.value = null; // it is drawn into now
    const mask = camera.layers.mask;
    camera.layers.disable(LINES);
    scene.overrideMaterial = this.plain;
    renderer.setRenderTarget(this.shape);
    renderer.render(scene, camera);
    scene.overrideMaterial = null;
    camera.layers.mask = mask;
    for (const [material, target] of [[this.find, this.targets[0]], [this.smooth, this.targets[1]]]) {
      this.sheet.material = material;
      renderer.setRenderTarget(target);
      renderer.render(this.scene, this.camera);
    }
    renderer.setRenderTarget(null);
    seen.shade.value = this.targets[1].texture;
    seen.shadePower.value = POWER * strength;
  }

  static none() { seen.shadePower.value = 0; }
}
