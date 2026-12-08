#version 450
#extension GL_GOOGLE_include_directive : require
#include "common.glsl"

layout(location = 0) flat out uint v_inst;

void main() {
    uint id = uint(gl_InstanceIndex);
    Inst I = insts[id];
    uint v = uint(gl_VertexIndex);
    // Two triangles: (0,0) (1,0) (1,1), (0,0) (1,1) (0,1).
    vec2 corner = vec2((v == 1u || v == 2u || v == 4u) ? 1.0 : 0.0, (v == 2u || v == 4u || v == 5u) ? 1.0 : 0.0);
    vec2 px = vec2(I.origin) + corner * vec2(CELL_W, CELL_H);
    gl_Position = vec4((px - vec2(pc.origin)) / pc.size * 2.0 - 1.0, 0.0, 1.0);
    v_inst = id;
}
