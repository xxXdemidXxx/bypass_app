use eframe::{
    egui_wgpu::{WgpuConfiguration, WgpuSetupCreateNew},
    AppCreator, NativeOptions,
};
use std::sync::Arc;
use wgpu::{Backends, MemoryHints, PowerPreference};

fn graphics(backends: Backends) -> WgpuConfiguration {
    let mut setup = WgpuSetupCreateNew::without_display_handle();
    setup.instance_descriptor.backends = backends;
    setup.power_preference = PowerPreference::from_env().unwrap_or(PowerPreference::LowPower);
    // Keep egui's backend-specific limits, but use smaller allocation pools.
    let descriptor = setup.device_descriptor;
    setup.device_descriptor = Arc::new(move |adapter| wgpu::DeviceDescriptor {
        memory_hints: MemoryHints::MemoryUsage,
        ..descriptor(adapter)
    });
    WgpuConfiguration {
        wgpu_setup: setup.into(),
        ..Default::default()
    }
}

pub(super) fn run(
    name: &str,
    mut options: NativeOptions,
    create: AppCreator<'_>,
) -> eframe::Result {
    // Probing all backends up front also loads their drivers on hybrid laptops.
    let preferred = Backends::from_env().unwrap_or(Backends::GL);
    options.wgpu_options = graphics(preferred);
    if preferred != Backends::GL {
        return eframe::run_native(name, options, create);
    }
    run_with_fallback(name, options, create)
}

fn run_with_fallback(name: &str, options: NativeOptions, create: AppCreator<'_>) -> eframe::Result {
    // eframe reuses the event loop. Retry only if graphics initialization failed
    // before consuming the single app creator (splash, tray and worker).
    let mut fallback = options.clone();
    let mut create = Some(create);
    let result = eframe::run_native(
        name,
        options,
        Box::new(|cc| create.take().expect("single app creator")(cc)),
    );
    if matches!(result, Err(eframe::Error::Wgpu(_))) {
        if let Some(create) = create {
            fallback.wgpu_options = graphics(Backends::VULKAN | Backends::DX12);
            return eframe::run_native(name, fallback, create);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui_wgpu::WgpuSetup;

    #[test]
    #[ignore = "opens a dedicated test window on an interactive Windows desktop"]
    fn unavailable_gl() {
        use winit::platform::windows::EventLoopBuilderExtWindows;

        struct Close;
        impl eframe::App for Close {
            fn ui(&mut self, ui: &mut eframe::egui::Ui, _: &mut eframe::Frame) {
                ui.ctx()
                    .send_viewport_cmd(eframe::egui::ViewportCommand::Close);
            }
        }

        let mut options = NativeOptions {
            event_loop_builder: Some(Box::new(|builder| {
                builder.with_any_thread(true);
            })),
            wgpu_options: graphics(Backends::GL),
            ..Default::default()
        };
        let WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup else {
            unreachable!()
        };
        setup.native_adapter_selector = Some(Arc::new(|_, _| Err("no GL adapter".into())));
        let mut backend = None;
        run_with_fallback(
            "ByPass graphics test",
            options,
            Box::new(|cc| {
                let state = cc.wgpu_render_state.as_ref().unwrap();
                backend = Some(state.adapter.get_info().backend);
                Ok(Box::new(Close))
            }),
        )
        .unwrap();
        assert!(matches!(
            backend,
            Some(wgpu::Backend::Vulkan | wgpu::Backend::Dx12)
        ));
    }
}
