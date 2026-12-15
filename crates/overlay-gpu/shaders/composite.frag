#version 450
layout(set = 1, binding = 0) uniform sampler2D layer;
layout(location = 0) in vec2 v_uv;
layout(location = 1) flat in float v_opacity;
layout(location = 0) out vec4 o;

void main() {
#ifdef INK
    o = texture(layer, v_uv).rrrg * v_opacity;
#else
    o = texture(layer, v_uv) * v_opacity;
#endif
}
