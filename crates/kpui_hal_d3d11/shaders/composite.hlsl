// Isolated offscreen group opacity composite using one premultiplied layer sample.

Texture2D<float4> LayerTexture : register(t0);
cbuffer CompositeConstants : register(b0) {
    float2 viewport_size;
    float layer_opacity;
    float constant_padding;
};

struct CompositeVertex {
    float4 position : SV_Position;
    float2 pixel : TEXCOORD0;
};

CompositeVertex vs_main(uint vertex_id : SV_VertexID) {
    static const float2 corners[6] = {
        float2(0, 0), float2(1, 0), float2(1, 1),
        float2(0, 0), float2(1, 1), float2(0, 1)
    };
    float2 pixel = corners[vertex_id] * viewport_size;
    CompositeVertex output;
    output.position = float4(2.0 * pixel.x / viewport_size.x - 1.0,
                             1.0 - 2.0 * pixel.y / viewport_size.y, 0.0, 1.0);
    output.pixel = pixel;
    return output;
}

float4 ps_main(CompositeVertex input) : SV_Target0 {
    float4 source = LayerTexture.Load(int3(int2(input.pixel), 0));
    return source * saturate(layer_opacity);
}
