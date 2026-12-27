/**
 * All three shaders draw many copies of a square, one per block, wire segment
 * or letter. All scopes share them.
 */
const PLACE = `
uniform mat3 uProjectionMatrix;
uniform mat3 uWorldTransformMatrix;
uniform mat3 uTransformMatrix;
// How visible the scope is, in the last component.
uniform vec4 uColor;

vec4 onScreen(vec2 position) {
  mat3 matrix = uProjectionMatrix * uWorldTransformMatrix * uTransformMatrix;
  return vec4((matrix * vec3(position, 1.0)).xy, 0.0, 1.0);
}
`;

export const BLOCK_VERTEX = `#version 300 es
in vec2 aCorner;
in vec4 aRect;
in vec4 aColor;
out vec2 vFromCenter;
flat out vec2 vHalfSize;
flat out vec4 vColor;
flat out float vVisibility;
${PLACE}
void main() {
  vVisibility = uColor.a;
  vHalfSize = aRect.zw * 0.5;
  vFromCenter = (aCorner - 0.5) * aRect.zw;
  vColor = aColor;
  gl_Position = onScreen(aRect.xy + aCorner * aRect.zw);
}
`;

export const BLOCK_FRAGMENT = `#version 300 es
in vec2 vFromCenter;
flat in vec2 vHalfSize;
flat in vec4 vColor;
flat in float vVisibility;
out vec4 finalColor;

const vec3 BORDER = vec3(0.33, 0.42, 0.56);

void main() {
  // The size of a screen pixel, so that borders are equally thin at any zoom.
  float pixel = fwidth(vFromCenter.x);
  float radius = min(6.0, min(vHalfSize.x, vHalfSize.y));
  vec2 corner = abs(vFromCenter) - vHalfSize + radius;
  float outside = (length(max(corner, 0.0)) + min(max(corner.x, corner.y), 0.0) - radius) / pixel;
  float inside = clamp(0.5 - outside, 0.0, 1.0);
  // Blocks of a few pixels would be all border.
  float border = clamp(outside + 1.5, 0.0, 1.0) * clamp(vHalfSize.y / pixel / 6.0, 0.25, 1.0);
  finalColor = vec4(mix(vColor.rgb, BORDER, border), 1.0) * vColor.a * inside * vVisibility;
}
`;

/** How strong wires are that the budget has no room for. */
const REST = 0.15;

export const WIRE_VERTEX = `#version 300 es
in vec2 aCorner;
in vec4 aSegment;
in vec4 aColor;
in float aWidth;
// The rank of the heaviest wire it is a part of.
in float aRank;
// The last rank that is drawn at full strength.
uniform float uLastRank;
flat out vec4 vColor;
${PLACE}
void main() {
  float scale = uWorldTransformMatrix[0][0] * uTransformMatrix[0][0];
  // Thinner than a pixel cannot be drawn, so fade instead. Up close, wires of
  // the containers around must not grow into bars.
  float width = clamp(aWidth, 1.0 / scale, max(1.0, aWidth) / scale);
  vColor = vec4(aColor.rgb, 1.0) * aColor.a * uColor.a;
  // Those that matter most stay visible from afar.
  vColor *= aColor.a == 1.0 ? 1.0 : min(1.0, aWidth * scale);
  // The next third of the ranks fades out, so that wires do not flicker when the camera moves.
  float past = (aRank - uLastRank) / (1.0 + uLastRank / 3.0);
  vColor *= mix(1.0, ${REST.toFixed(2)}, clamp(past, 0.0, 1.0));
  vec2 along = aSegment.zw - aSegment.xy;
  float distance = length(along);
  along = distance > 0.0 ? along / distance : vec2(1.0, 0.0);
  vec2 across = vec2(-along.y, along.x);
  // Half a width more on each end closes the gap at corners.
  float reach = aCorner.x * (distance + width) - width * 0.5;
  gl_Position = onScreen(aSegment.xy + along * reach + across * (aCorner.y - 0.5) * width);
}
`;

export const WIRE_FRAGMENT = `#version 300 es
flat in vec4 vColor;
out vec4 finalColor;

void main() {
  finalColor = vColor;
}
`;

/** Letters lower than this many pixels are left out. */
export const SMALLEST_LETTERS = 5;

/**
 * A small container shows only its name, which keeps the map readable and limits what there is to
 * draw. A larger one shows its contents. In between, the name fades out and the contents fade in,
 * depending on how large the contents are on the screen, in pixels.
 */
export const NAME_FADES = { from: 130, to: 185 };
export const CONTENTS_FADE = { from: 165, to: 220 };

export const LETTER_VERTEX = `#version 300 es
in vec2 aCorner;
in vec4 aRect;
in vec4 aCell;
// Font size, and the size of the contents of the block. Zero if this has nothing to do with
// contents, and negative if it goes away when they appear.
in vec2 aLook;
out vec2 vCell;
flat out float vOpacity;
${PLACE}
float progress(float size, float start, float end) {
  return clamp((size - start) / (end - start), 0.0, 1.0);
}

void main() {
  float scale = uWorldTransformMatrix[0][0] * uTransformMatrix[0][0];
  vOpacity = uColor.a * smoothstep(${SMALLEST_LETTERS.toFixed(1)}, ${(SMALLEST_LETTERS + 3).toFixed(1)}, aLook.x * scale);
  if (aLook.y > 0.0) {
    vOpacity *= progress(aLook.y * scale, ${CONTENTS_FADE.from.toFixed(1)}, ${CONTENTS_FADE.to.toFixed(1)});
  } else if (aLook.y < 0.0) {
    vOpacity *= 1.0 - progress(-aLook.y * scale, ${NAME_FADES.from.toFixed(1)}, ${NAME_FADES.to.toFixed(1)});
  }
  vCell = aCell.xy + aCorner * aCell.zw;
  gl_Position = onScreen(aRect.xy + aCorner * aRect.zw);
}
`;

export const LETTER_FRAGMENT = `#version 300 es
in vec2 vCell;
flat in float vOpacity;
uniform sampler2D uAtlas;
out vec4 finalColor;

void main() {
  // The atlas holds distances to the outline: 0.75 on it, more inside.
  float distance = texture(uAtlas, vCell).r;
  float soft = fwidth(distance) * 0.7;
  finalColor = vec4(0.88, 0.91, 0.96, 1.0) * smoothstep(0.75 - soft, 0.75 + soft, distance) * vOpacity;
}
`;
