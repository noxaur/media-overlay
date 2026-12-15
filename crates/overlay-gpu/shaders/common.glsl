// Shared by every shader: the frame's data and the push constants. Layouts match `src/frame.rs`.

const uint CELL_W = 32u;
const uint CELL_H = 16u;
const uint NONE = 0xFFFFFFFFu;

// Paint kinds (`frame::Kind`).
const uint K_SOLID = 0u;
const uint K_LINEAR = 1u;
const uint K_RADIAL = 2u;
const uint K_CONIC = 3u;
const uint K_IMAGE = 4u;
const uint K_MASK = 5u;
const uint K_VINYL = 6u;

// Blend modes the fill shader writes for (`frame::Blend`).
const uint B_NORMAL = 0u;
const uint B_MULTIPLY = 1u;
const uint B_COPY = 2u;
const uint B_DEST_IN = 3u;

// One quad of a fill: a cell of a path's grid placed in device pixels, and the draw it belongs to.
struct Inst {
    ivec2 origin;
    uint cell;
    uint draw;
};

// Where a cell's segments are, and the winding carried in from its left, per row (NONE for none).
struct Cell {
    uint seg_off;
    uint seg_count;
    uint backdrop;
    uint rows; // Optional scanline masks for monochrome paths.
};

struct Draw {
    vec4 color;   // premultiplied colour (solid, mask tint); .a scales gradients and images
    vec4 m0;      // device pixel -> paint space: a, b, c, d
    vec4 m1;      // tx, ty, -, -
    vec4 p;       // paint parameters
    uvec4 k;      // kind, flags (bit 0: even-odd), stops offset, stops count
    uvec4 c;      // clips offset, clips count, material offset, blend
};

layout(std430, set = 0, binding = 0) readonly buffer Segs { vec4 segs[]; };
layout(std430, set = 0, binding = 1) readonly buffer Cells { Cell cells[]; };
layout(std430, set = 0, binding = 2) readonly buffer Insts { Inst insts[]; };
layout(std430, set = 0, binding = 3) readonly buffer Draws { Draw draws[]; };
layout(std430, set = 0, binding = 4) readonly buffer Words { uint words[]; };

layout(push_constant) uniform PC {
    ivec2 origin;  // the target's top-left in device pixels
    vec2 size;     // the target's size in pixels
    uvec4 arg;
} pc;

float wf(uint i) {
    return uintBitsToFloat(words[i]);
}
