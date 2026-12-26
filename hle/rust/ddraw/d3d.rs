// SPDX-License-Identifier: MIT
//! Direct3D 7 (stub until ported).

pub const DIRECT3D_METHODS: [&str; 8] = [
    "QueryInterface",
    "AddRef",
    "Release",
    "EnumDevices",
    "CreateDevice",
    "CreateVertexBuffer",
    "EnumZBufferFormats",
    "EvictManagedTextures",
];
pub const DEVICE_METHODS: [&str; 49] = [
    "QueryInterface",
    "AddRef",
    "Release",
    "GetCaps",
    "EnumTextureFormats",
    "BeginScene",
    "EndScene",
    "GetDirect3D",
    "SetRenderTarget",
    "GetRenderTarget",
    "Clear",
    "SetTransform",
    "GetTransform",
    "SetViewport",
    "MultiplyTransform",
    "GetViewport",
    "SetMaterial",
    "GetMaterial",
    "SetLight",
    "GetLight",
    "SetRenderState",
    "GetRenderState",
    "BeginStateBlock",
    "EndStateBlock",
    "PreLoad",
    "DrawPrimitive",
    "DrawIndexedPrimitive",
    "SetClipStatus",
    "GetClipStatus",
    "DrawPrimitiveStrided",
    "DrawIndexedPrimitiveStrided",
    "DrawPrimitiveVB",
    "DrawIndexedPrimitiveVB",
    "ComputeSphereVisibility",
    "GetTexture",
    "SetTexture",
    "GetTextureStageState",
    "SetTextureStageState",
    "ValidateDevice",
    "ApplyStateBlock",
    "CaptureStateBlock",
    "DeleteStateBlock",
    "CreateStateBlock",
    "Load",
    "LightEnable",
    "GetLightEnable",
    "SetClipPlane",
    "GetClipPlane",
    "GetInfo",
];
pub const VERTEX_BUFFER_METHODS: [&str; 9] = [
    "QueryInterface",
    "AddRef",
    "Release",
    "Lock",
    "Unlock",
    "ProcessVertices",
    "GetVertexBufferDesc",
    "Optimize",
    "ProcessVerticesStrided",
];

/// Draw what is queued: before anything else reads, writes or frees a surface's pixels. The
/// caller does not hold DirectDraw's display.
pub fn flush() {}

/// The pixels of surface `o` made whole again from its picture on the hardware (nothing if it
/// has none).
pub fn resolve(_o: usize) {}

/// A new IDirect3D7: its guest interface.
pub fn create() -> u32 {
    0
}

pub fn register() {}
