// Grayscale R8_UNORM glyph coverage and opaque ClearType dual-source output.

struct GlyphInstance {
    float2 pos;
    uint size_q16;
    uint atlas_uv_q16;
    uint color;
    uint atlas_page_and_flags;
    uint xform_and_clip;
    uint reserved;
};

StructuredBuffer<GlyphInstance> Instances : register(t0);
Texture2D<float> GlyphAtlas : register(t1);
cbuffer FrameConstants : register(b0) {
    float2 viewport_size;
    float2 frame_padding;
};

struct GlyphVertex {
    float4 position : SV_Position;
    float2 local_px : TEXCOORD0;
    nointerpolation uint2 size_px : TEXCOORD1;
    nointerpolation uint2 atlas_uv : TEXCOORD2;
    nointerpolation uint color : TEXCOORD3;
};

float4 unpack_premul_rgba(uint packed) {
    return float4(packed & 255, (packed >> 8) & 255,
                  (packed >> 16) & 255, packed >> 24) / 255.0;
}

GlyphVertex vs_main(uint vertex_id : SV_VertexID, uint instance_id : SV_InstanceID) {
    static const float2 corners[6] = {
        float2(0, 0), float2(1, 0), float2(1, 1),
        float2(0, 0), float2(1, 1), float2(0, 1)
    };
    GlyphInstance instance = Instances[instance_id];
    float2 uv = corners[vertex_id];
    uint2 packed_size = uint2(instance.size_q16 & 65535, instance.size_q16 >> 16);
    uint2 packed_uv = uint2(instance.atlas_uv_q16 & 65535, instance.atlas_uv_q16 >> 16);
    float2 size = float2(packed_size);
    float2 pixel = instance.pos + uv * size;
    GlyphVertex output;
    output.position = float4(2.0 * pixel.x / viewport_size.x - 1.0,
                             1.0 - 2.0 * pixel.y / viewport_size.y, 0.0, 1.0);
    output.local_px = uv * size;
    output.size_px = packed_size;
    output.atlas_uv = packed_uv;
    output.color = instance.color;
    return output;
}

uint stem_contrast_adjust(uint coverage, uint foreground_luma) {
    float c = float(coverage) / 255.0;
    float distance = abs(2.0 * float(foreground_luma) / 255.0 - 1.0);
    float delta = c * (1.0 - c) * (2.0 * c - 1.0) * distance * 0.25;
    float adjusted = float(coverage) + (delta < 0.0 ? -floor(-delta * 255.0 + 0.5)
                                                    : floor(delta * 255.0 + 0.5));
    return uint(clamp(adjusted, 0.0, 255.0));
}

float4 ps_main(GlyphVertex input) : SV_Target0 {
    int2 pixel = int2(input.atlas_uv + uint2(input.local_px));
    uint coverage = uint(round(saturate(GlyphAtlas.Load(int3(pixel, 0))) * 255.0));
    float4 foreground = unpack_premul_rgba(input.color);
    uint luma = uint(round(dot(foreground.rgb / max(foreground.a, 0.00001),
                               float3(77.0, 150.0, 29.0) / 256.0) * 255.0));
    float cov = float(stem_contrast_adjust(coverage, luma)) / 255.0;
    return float4(foreground.rgb * cov, foreground.a * cov);
}

struct ClearTypeOutput {
    float4 color : SV_Target0;
    float4 coverage : SV_Target1;
};

ClearTypeOutput ps_cleartype(GlyphVertex input) {
    int2 pixel = int2(input.atlas_uv.x + uint(input.local_px.x) * 3,
                      input.atlas_uv.y + uint(input.local_px.y));
    float red = GlyphAtlas.Load(int3(pixel, 0));
    float green = GlyphAtlas.Load(int3(pixel + int2(1, 0), 0));
    float blue = GlyphAtlas.Load(int3(pixel + int2(2, 0), 0));
    float4 foreground = unpack_premul_rgba(input.color);
    ClearTypeOutput output;
    output.color = float4(foreground.rgb, 1.0);
    output.coverage = float4(red, green, blue, 1.0);
    return output;
}
