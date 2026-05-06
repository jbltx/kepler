// Hello-triangle in HLSL — three vertices baked into the shader, indexed by
// SV_VertexID. Compiled to SPIR-V via glslang's HLSL frontend at build time.
//
// We share one source file with two entry points (VSMain, PSMain) — that's
// the standard HLSL shape and matches how D3D and Vulkan host code refer to
// shader stages.

static const float2 kPositions[3] = {
    float2( 0.0, -0.6),
    float2( 0.6,  0.5),
    float2(-0.6,  0.5)
};

static const float3 kColors[3] = {
    float3(0.93, 0.31, 0.45),  // pink
    float3(0.45, 0.85, 0.55),  // green
    float3(0.36, 0.62, 0.94)   // blue
};

struct VSOutput {
    float4 position : SV_Position;
    float3 color    : COLOR0;
};

VSOutput VSMain(uint vid : SV_VertexID) {
    VSOutput o;
    o.position = float4(kPositions[vid], 0.0, 1.0);
    o.color    = kColors[vid];
    return o;
}

float4 PSMain(VSOutput input) : SV_Target0 {
    return float4(input.color, 1.0);
}
