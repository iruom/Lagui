/// The module of `shader`, whose loops must all end.
///
/// To every loop wgpu adds a count that ends it, in case it never would. With
/// it the driver of a phone's Adreno 660 draws the wrong thing or nothing, so
/// on Android the module is made without wgpu's checks.
#[allow(unsafe_code)]
pub fn shader_module(device: &wgpu::Device, shader: wgpu::ShaderModuleDescriptor) -> wgpu::ShaderModule {
    if cfg!(target_os = "android") {
        // SAFETY: the shaders are Lagui's own: their loops end, and they read
        // within what is bound to them.
        unsafe { device.create_shader_module_trusted(shader, wgpu::ShaderRuntimeChecks::unchecked()) }
    } else {
        device.create_shader_module(shader)
    }
}
