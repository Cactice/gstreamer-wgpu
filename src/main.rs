use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use winit::{
    event::*,
    event_loop::EventLoop,
    window::WindowBuilder,
};
use std::borrow::Cow;

fn main() {
    env_logger::init();
    pollster::block_on(run());
}

async fn run() {
    // Initialize GStreamer
    gst::init().unwrap();

    let event_loop = EventLoop::new().unwrap();
    let window = std::sync::Arc::new(WindowBuilder::new().build(&event_loop).unwrap());

    // Initialize wgpu
    let instance = wgpu::Instance::default();
    let surface = instance.create_surface(window.clone()).unwrap();
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::default(),
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        })
        .await
        .unwrap();

    let (device, queue) = adapter
        .request_device(
            &wgpu::DeviceDescriptor {
                label: None,
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
                memory_hints: wgpu::MemoryHints::Performance,
            },
            None,
        )
        .await
        .unwrap();

    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Shader"),
        source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(include_str!("shader.wgsl"))),
    });

    let texture_bind_group_layout =
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        multisampled: false,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
            label: Some("texture_bind_group_layout"),
        });

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Render Pipeline Layout"),
        bind_group_layouts: &[&texture_bind_group_layout],
        push_constant_ranges: &[],
    });

    let swapchain_capabilities = surface.get_capabilities(&adapter);
    let swapchain_format = swapchain_capabilities.formats[0];

    let render_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Render Pipeline"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format: swapchain_format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: None,
            polygon_mode: wgpu::PolygonMode::Fill,
            unclipped_depth: false,
            conservative: false,
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState {
            count: 1,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        multiview: None,
        cache: None,
    });

    let mut config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format: swapchain_format,
        width: window.inner_size().width,
        height: window.inner_size().height,
        present_mode: swapchain_capabilities.present_modes[0],
        alpha_mode: swapchain_capabilities.alpha_modes[0],
        view_formats: vec![],
        desired_maximum_frame_latency: 2,
    };
    surface.configure(&device, &config);

    // GStreamer Pipeline
    let args: Vec<String> = std::env::args().collect();
    let pipeline_str = if args.len() > 1 {
        format!(
            "filesrc location={} ! decodebin ! videoconvert ! capsfilter name=capsfilter ! appsink name=appsink",
            args[1]
        )
    } else {
        println!("Usage: {} [VIDEO_FILE]", args[0]);
        println!("No video file provided, using videotestsrc.");
        "videotestsrc ! videoconvert ! capsfilter name=capsfilter ! appsink name=appsink".to_string()
    };

    let pipeline = gst::parse::launch(&pipeline_str).unwrap();
    let pipeline = pipeline.downcast::<gst::Pipeline>().unwrap();

    let appsink = pipeline.by_name("appsink").unwrap().downcast::<gst_app::AppSink>().unwrap();
    let capsfilter = pipeline.by_name("capsfilter").unwrap();

    let caps = gst::Caps::builder("video/x-raw")
        .field("format", "RGBA")
        .build();
    capsfilter.set_property("caps", &caps);

    appsink.set_callbacks(
        gst_app::AppSinkCallbacks::builder()
            .new_sample(|_appsink| {
                // We just wake up the main loop to pull the sample there
                // In a real app you might want to send the sample through a channel
                // But here we'll just poll in the render loop for simplicity or use a channel if needed.
                // Actually, let's use a channel to send the sample to the main loop.
                Ok(gst::FlowSuccess::Ok)
            })
            .build(),
    );

    pipeline.set_state(gst::State::Playing).unwrap();

    // Create a texture to hold the video frame
    let mut texture_size = wgpu::Extent3d {
        width: 320, // Default videotestsrc size
        height: 240,
        depth_or_array_layers: 1,
    };
    let mut video_texture = device.create_texture(&wgpu::TextureDescriptor {
        size: texture_size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        label: Some("Video Texture"),
        view_formats: &[],
    });

    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Nearest,
        mipmap_filter: wgpu::FilterMode::Nearest,
        ..Default::default()
    });

    let mut bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        layout: &texture_bind_group_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&video_texture.create_view(&wgpu::TextureViewDescriptor::default())),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&sampler),
            },
        ],
        label: Some("diffuse_bind_group"),
    });

    let bus = pipeline.bus().unwrap();

    let window_clone = window.clone();
    event_loop.run(move |event, target| {
        // Check for GStreamer messages
        for msg in bus.iter() {
            match msg.view() {
                gst::MessageView::Error(err) => {
                    eprintln!(
                        "Error received from element {:?}: {}",
                        err.src().map(|s| s.path_string()),
                        err.error()
                    );
                    eprintln!("Debugging information: {:?}", err.debug());
                    target.exit();
                    return;
                }
                gst::MessageView::Eos(..) => {
                    println!("End-Of-Stream reached.");
                    // Optional: loop the video
                    // pipeline.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT, gst::ClockTime::ZERO).unwrap();
                }
                _ => (),
            }
        }

        match event {
            Event::WindowEvent {
                ref event,
                window_id,
            } if window_id == window_clone.id() => match event {
                WindowEvent::CloseRequested
                | WindowEvent::KeyboardInput {
                    event:
                        KeyEvent {
                            state: ElementState::Pressed,
                            physical_key: winit::keyboard::PhysicalKey::Code(winit::keyboard::KeyCode::Escape),
                            ..
                        },
                    ..
                } => {
                    let _ = pipeline.set_state(gst::State::Null);
                    target.exit();
                }
                WindowEvent::Resized(physical_size) => {
                    if physical_size.width > 0 && physical_size.height > 0 {
                        config.width = physical_size.width;
                        config.height = physical_size.height;
                        surface.configure(&device, &config);
                    }
                }
                WindowEvent::RedrawRequested => {
                    // Check for new video frames
                    if let Some(sample) = appsink.try_pull_sample(gst::ClockTime::ZERO) {
                        let caps = sample.caps().expect("Sample without caps");
                        let structure = caps.structure(0).expect("Caps without structure");
                        let width = structure.get::<i32>("width").expect("No width in caps") as u32;
                        let height = structure.get::<i32>("height").expect("No height in caps") as u32;

                        if width != texture_size.width || height != texture_size.height {
                            println!("Resizing texture to {}x{}", width, height);
                            texture_size.width = width;
                            texture_size.height = height;

                            video_texture = device.create_texture(&wgpu::TextureDescriptor {
                                size: texture_size,
                                mip_level_count: 1,
                                sample_count: 1,
                                dimension: wgpu::TextureDimension::D2,
                                format: wgpu::TextureFormat::Rgba8Unorm,
                                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                                label: Some("Video Texture"),
                                view_formats: &[],
                            });

                            bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                                layout: &texture_bind_group_layout,
                                entries: &[
                                    wgpu::BindGroupEntry {
                                        binding: 0,
                                        resource: wgpu::BindingResource::TextureView(&video_texture.create_view(&wgpu::TextureViewDescriptor::default())),
                                    },
                                    wgpu::BindGroupEntry {
                                        binding: 1,
                                        resource: wgpu::BindingResource::Sampler(&sampler),
                                    },
                                ],
                                label: Some("diffuse_bind_group"),
                            });
                        }

                        let buffer = sample.buffer().unwrap();
                        let map = buffer.map_readable().unwrap();

                        queue.write_texture(
                            wgpu::ImageCopyTexture {
                                texture: &video_texture,
                                mip_level: 0,
                                origin: wgpu::Origin3d::ZERO,
                                aspect: wgpu::TextureAspect::All,
                            },
                            &map,
                            wgpu::ImageDataLayout {
                                offset: 0,
                                bytes_per_row: Some(4 * width),
                                rows_per_image: Some(height),
                            },
                            texture_size,
                        );
                    }

                    let output = match surface.get_current_texture() {
                        Ok(output) => output,
                        Err(wgpu::SurfaceError::Lost) => {
                            surface.configure(&device, &config);
                            return;
                        }
                        Err(wgpu::SurfaceError::OutOfMemory) => {
                            target.exit();
                            return;
                        }
                        Err(e) => {
                            eprintln!("{:?}", e);
                            return;
                        }
                    };
                    let view = output
                        .texture
                        .create_view(&wgpu::TextureViewDescriptor::default());
                    let mut encoder =
                        device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("Render Encoder"),
                        });

                    {
                        let mut render_pass =
                            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                                label: Some("Render Pass"),
                                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                    view: &view,
                                    resolve_target: None,
                                    ops: wgpu::Operations {
                                        load: wgpu::LoadOp::Clear(wgpu::Color {
                                            r: 0.1,
                                            g: 0.2,
                                            b: 0.3,
                                            a: 1.0,
                                        }),
                                        store: wgpu::StoreOp::Store,
                                    },
                                })],
                                depth_stencil_attachment: None,
                                timestamp_writes: None,
                                occlusion_query_set: None,
                            });

                        render_pass.set_pipeline(&render_pipeline);
                        render_pass.set_bind_group(0, &bind_group, &[]);
                        render_pass.draw(0..3, 0..1);
                    }

                    queue.submit(std::iter::once(encoder.finish()));
                    output.present();

                    // Request next frame
                    window.request_redraw();
                }
                _ => {}
            },
            Event::AboutToWait => {
                window.request_redraw();
            }
            _ => {}
        }
    }).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pipeline_creation() {
        gst::init().unwrap();

        let pipeline = gst::Pipeline::with_name("test-pipeline");
        let src = gst::ElementFactory::make("videotestsrc")
            .name("src")
            .build()
            .unwrap();
        let videoconvert = gst::ElementFactory::make("videoconvert")
            .name("videoconvert")
            .build()
            .unwrap();
        let capsfilter = gst::ElementFactory::make("capsfilter")
            .name("capsfilter")
            .build()
            .unwrap();
        let appsink = gst_app::AppSink::builder().name("appsink").build();

        let caps = gst::Caps::builder("video/x-raw")
            .field("format", "RGBA")
            .build();
        capsfilter.set_property("caps", &caps);

        pipeline
            .add_many(&[&src, &videoconvert, &capsfilter, appsink.upcast_ref()])
            .unwrap();
        gst::Element::link_many(&[&src, &videoconvert, &capsfilter, appsink.upcast_ref()]).unwrap();

        pipeline.set_state(gst::State::Playing).unwrap();

        // Wait for a bit to see if it runs without error
        std::thread::sleep(std::time::Duration::from_millis(500));

        let (success, state, _) = pipeline.state(gst::ClockTime::from_seconds(1));
        assert!(success.is_ok());
        assert_eq!(state, gst::State::Playing);

        pipeline.set_state(gst::State::Null).unwrap();
    }
}
