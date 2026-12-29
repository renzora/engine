//! Renders the cloud march to PNG files, on a GPU of its own.
//!
//! The march is a compute shader, and nothing short of running it says what a
//! sky looks like: the unit tests can prove it compiles and that its inputs
//! are sane, not that a cumulus has a dark base. This bakes the same noise the
//! engine bakes (`clouds_bake.wesl`), packs the uniform with the engine's own
//! `deck_uniform` from a `CloudsData`, runs `clouds.wesl` through a small entry
//! point of its own, and lays the result over a plain sky. No editor, no
//! window, no scene.
//!
//! Ignored by default, because it needs a real GPU and writes files:
//!
//! ```sh
//! cargo test --profile dist -p renzora_clouds --test render_frames -- --ignored --nocapture
//! ```
//!
//! Frames land in `target/cloud-frames/`, or in `RENZORA_CLOUD_FRAMES` if set.
//! The sky behind the clouds is a stand-in gradient, not the engine's
//! atmosphere, and the tonemap is a plain filmic curve: judge the clouds, not
//! the blue.

use std::path::PathBuf;

use bevy::light::atmosphere::ScatteringMedium;
use bevy::math::{Vec2, Vec3, Vec4};
use bevy::render::render_resource::encase::UniformBuffer;
use bevy::render::render_resource::ShaderType;
use renzora_clouds::sky::Sky;
use renzora_clouds::{deck_uniform, CloudsData, CloudsUniform, DeckFrame, KeyLight, SkyTransfer};

const WIDTH: u32 = 960;
const HEIGHT: u32 = 544;

/// The march's own entry point for this test: one ray per pixel from a pinhole
/// camera, averaged over `spp` dither offsets the way the temporal AA averages
/// the engine's over frames.
const ENTRY: &str = "
struct HarnessView {
    eye: vec4<f32>,
    forward: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    // xy = size in pixels, z = samples per pixel, w = which frame's dither.
    size: vec4<f32>,
}

@group(1) @binding(0) var<uniform> harness: HarnessView;
@group(1) @binding(1) var harness_out: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8, 1)
fn harness_main(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = textureDimensions(harness_out);
    if id.x >= dims.x || id.y >= dims.y {
        return;
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / harness.size.xy;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let dir = normalize(harness.forward.xyz + harness.right.xyz * ndc.x + harness.up.xyz * ndc.y);

    // The engine's own dither: interleaved gradient noise over the texel,
    // shifted every frame (see `lowres.wesl`).
    let noise_at = vec2<f32>(id.xy) + harness.size.w * 5.588238;
    let base = fract(52.9829189 * fract(dot(noise_at, vec2<f32>(0.06711056, 0.00583715))));
    let spp = u32(harness.size.z);
    var sum = vec4<f32>(0.0);
    for (var s = 0u; s < spp; s += 1u) {
        sum += march_clouds(harness.eye.xyz, dir, fract(base + f32(s) * 0.61803399));
    }
    textureStore(harness_out, id.xy, sum / f32(spp));
}
";

#[derive(ShaderType)]
struct HarnessView {
    eye: Vec4,
    forward: Vec4,
    right: Vec4,
    up: Vec4,
    size: Vec4,
}

/// One picture: a sky, a light and a camera.
struct Shot {
    name: &'static str,
    clouds: CloudsData,
    /// Where the light is, degrees above the horizon and round from +X.
    light_elevation: f32,
    light_azimuth: f32,
    /// Its illuminance in lux: 40 000 is the engine's reference sun.
    illuminance: f32,
    /// Camera: metres up, degrees of pitch, degrees of yaw from +X.
    altitude: f32,
    pitch: f32,
    yaw: f32,
    /// Display exposure on top of the engine's reference.
    exposure: f32,
}

impl Shot {
    fn day(name: &'static str, elevation: f32, pitch: f32, yaw: f32) -> Self {
        Self {
            name,
            clouds: CloudsData::default(),
            light_elevation: elevation,
            light_azimuth: 0.0,
            illuminance: 40_000.0,
            altitude: 2.0,
            pitch,
            yaw,
            exposure: 1.0,
        }
    }
}

fn shots() -> Vec<Shot> {
    let with = |mut shot: Shot, edit: fn(&mut Shot)| {
        edit(&mut shot);
        shot
    };
    vec![
        // The sun high and off to one side: lit faces and shadowed ones.
        Shot::day("01_noon_side", 55.0, 22.0, 70.0),
        // Looking toward the sun: silver linings and dark cores.
        Shot::day("02_noon_toward_sun", 40.0, 30.0, 8.0),
        // The sun behind the camera: the flat-lit case that goes grey.
        Shot::day("03_noon_sun_behind", 45.0, 20.0, 180.0),
        // Straight at the horizon: the deck's reach, and the haze.
        Shot::day("04_horizon", 50.0, 6.0, 110.0),
        // Golden hour.
        Shot::day("05_golden_hour", 7.0, 18.0, 25.0),
        // The sun on the horizon, most of its light gone.
        with(Shot::day("06_dusk", 0.5, 16.0, 20.0), |s| s.exposure = 6.0),
        // A full moon.
        with(Shot::day("07_moonlit", 40.0, 22.0, 60.0), |s| {
            s.illuminance = 0.6;
            s.exposure = 30_000.0;
        }),
        // Towers.
        with(Shot::day("08_towers", 35.0, 20.0, 80.0), |s| {
            s.clouds.cloud_type = 1.0;
            s.clouds.type_variation = 0.1;
            s.clouds.coverage = 0.5;
        }),
        // Flat sheets.
        with(Shot::day("09_stratus", 45.0, 22.0, 80.0), |s| {
            s.clouds.cloud_type = 0.05;
            s.clouds.type_variation = 0.0;
            s.clouds.coverage = 0.7;
        }),
        // Overcast.
        with(Shot::day("10_overcast", 50.0, 25.0, 80.0), |s| {
            s.clouds.coverage = 0.95;
        }),
        // The high layer alone, each of its three looks.
        with(Shot::day("11_cirrus_streaky", 45.0, 35.0, 70.0), |s| {
            s.clouds.coverage = 0.0;
            s.clouds.high_coverage = 0.6;
            s.clouds.high_type = 0.0;
        }),
        with(Shot::day("12_cirrus_wispy", 45.0, 35.0, 70.0), |s| {
            s.clouds.coverage = 0.0;
            s.clouds.high_coverage = 0.6;
            s.clouds.high_type = 0.5;
        }),
        with(Shot::day("13_altocumulus", 45.0, 35.0, 70.0), |s| {
            s.clouds.coverage = 0.0;
            s.clouds.high_coverage = 0.6;
            s.clouds.high_type = 1.0;
        }),
        // From above the deck, looking down across it.
        with(Shot::day("14_from_above", 35.0, -12.0, 60.0), |s| {
            s.altitude = 6500.0;
        }),
        // A deep deck with crisp edges and strong erosion: thin wisps, which
        // are what the march finds in one frame and misses in the next.
        with(Shot::day("16_deep_crisp", 20.0, 40.0, 100.0), |s| {
            s.clouds.bottom_height = 1500.0;
            s.clouds.top_height = 4200.0;
            s.clouds.raymarch_steps = 96;
            s.clouds.scale = 1.3;
            s.clouds.edge_softness = 0.05;
            s.clouds.detail_scale = 12.0;
            s.clouds.detail_strength = 0.5;
            s.clouds.high_coverage = 0.0;
        }),
        // The deck alone, with no high layer over it.
        with(Shot::day("15_deck_only", 50.0, 22.0, 70.0), |s| {
            s.clouds.high_coverage = 0.0;
        }),
    ]
}

fn direction(elevation: f32, azimuth: f32) -> Vec3 {
    let (e, a) = (elevation.to_radians(), azimuth.to_radians());
    Vec3::new(e.cos() * a.cos(), e.sin(), e.cos() * a.sin())
}

/// The uniform for a shot, through the engine's own packing and the engine's
/// own atmosphere coupling.
fn uniform_for(shot: &Shot) -> (CloudsUniform, SkyTransfer) {
    let medium = ScatteringMedium::earth(256, 256);
    let sky = Sky::new(&medium, 6_360_000.0, 6_460_000.0);
    let deck_altitude = (shot.clouds.bottom_height + shot.clouds.top_height) * 0.5;
    let reference = sky.reference(deck_altitude);
    let toward_light = direction(shot.light_elevation, shot.light_azimuth);
    let transfer = sky.transfer(deck_altitude, toward_light, &reference);

    let light = KeyLight {
        direction: toward_light,
        tint: Vec3::ONE,
        power: (shot.illuminance / 40_000.0) * renzora_clouds::twilight(shot.light_elevation),
    };
    let wind = Vec2::new(0.766, 0.643);
    let uniform = deck_uniform(
        &shot.clouds,
        &DeckFrame {
            light,
            transfer,
            wind_offset: Vec3::new(3.1, 0.0, 7.7),
            wind_direction: wind,
            morph_offset: Vec2::new(1.3, 2.9),
            detail_phase: 0.2,
            high_offset: Vec2::new(5.0, 11.0),
            view_steps: shot.clouds.raymarch_steps,
            shadow_steps: shot.clouds.shadow_steps,
        },
    );
    (uniform, transfer)
}

fn uniform_bytes<T: ShaderType + bevy::render::render_resource::encase::internal::WriteInto>(value: &T) -> Vec<u8> {
    let mut buffer = UniformBuffer::new(Vec::<u8>::new());
    buffer.write(value).expect("uniform encodes");
    buffer.into_inner()
}

// ── GPU ──────────────────────────────────────────────────────────────────────

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

fn gpu() -> Option<Gpu> {
    bevy::tasks::block_on(async {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            })
            .await
            .ok()?;
        println!("adapter: {}", adapter.get_info().name);
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor::default())
            .await
            .ok()?;
        Some(Gpu { device, queue })
    })
}

fn noise_texture(gpu: &Gpu, label: &str, size: u32, depth: u32, format: wgpu::TextureFormat) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: depth,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: if depth > 1 { wgpu::TextureDimension::D3 } else { wgpu::TextureDimension::D2 },
        format,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
        texture_binding_view_dimension: None,
        view_formats: &[],
    })
}

struct Noise {
    base: wgpu::TextureView,
    detail: wgpu::TextureView,
    cirrus: wgpu::TextureView,
}

/// Bake the three fields with the engine's own bake shader.
fn bake(gpu: &Gpu) -> Noise {
    use renzora_clouds::noise::{BASE_SIZE, CIRRUS_SIZE, DETAIL_SIZE};
    let float = wgpu::TextureFormat::Rgba16Float;
    let unorm = wgpu::TextureFormat::Rgba8Unorm;
    let view = |t: wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
    let noise = Noise {
        base: view(noise_texture(gpu, "base", BASE_SIZE, 1, float)),
        detail: view(noise_texture(gpu, "detail", DETAIL_SIZE, DETAIL_SIZE, float)),
        cirrus: view(noise_texture(gpu, "cirrus", CIRRUS_SIZE, 1, unorm)),
    };

    let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("clouds_bake"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../src/clouds_bake.wesl").into()),
    });
    // Each kernel writes one of the three, so each gets a layout of its own
    // with only its binding in it.
    let jobs: [(&str, u32, &wgpu::TextureView, [u32; 3]); 3] = [
        ("bake_base", 0, &noise.base, [BASE_SIZE.div_ceil(8), BASE_SIZE.div_ceil(8), 1]),
        ("bake_detail", 1, &noise.detail, [DETAIL_SIZE.div_ceil(4); 3]),
        ("bake_cirrus", 2, &noise.cirrus, [CIRRUS_SIZE.div_ceil(8), CIRRUS_SIZE.div_ceil(8), 1]),
    ];
    let started = std::time::Instant::now();
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    for (entry, binding, target, groups) in jobs {
        let pipeline = gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry),
            layout: None,
            module: &module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            cache: None,
        });
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(entry),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(target),
            }],
        });
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(groups[0], groups[1], groups[2]);
    }
    gpu.queue.submit([encoder.finish()]);
    gpu.device.poll(wgpu::PollType::wait_indefinitely()).expect("bake completes");
    println!("bake: {:.1} ms", started.elapsed().as_secs_f64() * 1000.0);
    noise
}

struct March {
    pipeline: wgpu::ComputePipeline,
    sampler: wgpu::Sampler,
    target: wgpu::Texture,
    target_view: wgpu::TextureView,
    readback: wgpu::Buffer,
}

fn march_pipeline(gpu: &Gpu) -> March {
    let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("clouds"),
        source: wgpu::ShaderSource::Wgsl(renzora_clouds::compute_shader_source(ENTRY).into()),
    });
    let pipeline = gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("clouds"),
        layout: None,
        module: &module,
        entry_point: Some("harness_main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        address_mode_w: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("frame"),
        size: wgpu::Extent3d {
            width: WIDTH,
            height: HEIGHT,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
        texture_binding_view_dimension: None,
        view_formats: &[],
    });
    let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: (WIDTH * HEIGHT * 8) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    March {
        pipeline,
        sampler,
        target,
        target_view,
        readback,
    }
}

fn uniform_buffer(gpu: &Gpu, bytes: &[u8]) -> wgpu::Buffer {
    use wgpu::util::DeviceExt;
    gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: bytes,
        usage: wgpu::BufferUsages::UNIFORM,
    })
}

struct Camera {
    eye: Vec3,
    forward: Vec3,
    right: Vec3,
    up: Vec3,
}

impl Camera {
    fn new(shot: &Shot) -> Self {
        let forward = direction(shot.pitch, shot.yaw);
        let right = forward.cross(Vec3::Y).normalize();
        let up = right.cross(forward).normalize();
        // 60 degrees of vertical field of view.
        let half_height = (30f32).to_radians().tan();
        let half_width = half_height * WIDTH as f32 / HEIGHT as f32;
        Self {
            eye: Vec3::new(0.0, shot.altitude, 0.0),
            forward,
            right: right * half_width,
            up: up * half_height,
        }
    }

    fn ray(&self, x: u32, y: u32) -> Vec3 {
        let u = (x as f32 + 0.5) / WIDTH as f32 * 2.0 - 1.0;
        let v = 1.0 - (y as f32 + 0.5) / HEIGHT as f32 * 2.0;
        (self.forward + self.right * u + self.up * v).normalize()
    }
}

/// March one shot and return its premultiplied RGBA, plus how long the GPU
/// took over it.
fn march(gpu: &Gpu, pass: &March, noise: &Noise, uniform: &CloudsUniform, camera: &Camera, spp: u32, frame: u32) -> (Vec<[f32; 4]>, f64) {
    let deck = uniform_buffer(gpu, &uniform_bytes(uniform));
    let view = uniform_buffer(
        gpu,
        &uniform_bytes(&HarnessView {
            eye: camera.eye.extend(0.0),
            forward: camera.forward.extend(0.0),
            right: camera.right.extend(0.0),
            up: camera.up.extend(0.0),
            size: Vec4::new(WIDTH as f32, HEIGHT as f32, spp as f32, frame as f32),
        }),
    );
    let texture = |binding, view| wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    };
    let sampler = |binding| wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::Sampler(&pass.sampler),
    };
    let deck_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("deck"),
        layout: &pass.pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: deck.as_entire_binding(),
            },
            texture(1, &noise.base),
            sampler(2),
            texture(3, &noise.detail),
            sampler(4),
            texture(5, &noise.cirrus),
        ],
    });
    let view_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("view"),
        layout: &pass.pipeline.get_bind_group_layout(1),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: view.as_entire_binding(),
            },
            texture(1, &pass.target_view),
        ],
    });

    let started = std::time::Instant::now();
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    {
        let mut compute = encoder.begin_compute_pass(&Default::default());
        compute.set_pipeline(&pass.pipeline);
        compute.set_bind_group(0, &deck_group, &[]);
        compute.set_bind_group(1, &view_group, &[]);
        compute.dispatch_workgroups(WIDTH.div_ceil(8), HEIGHT.div_ceil(8), 1);
    }
    gpu.queue.submit([encoder.finish()]);
    gpu.device.poll(wgpu::PollType::wait_indefinitely()).expect("march completes");
    let elapsed = started.elapsed().as_secs_f64() * 1000.0;

    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &pass.target,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &pass.readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(WIDTH * 8),
                rows_per_image: Some(HEIGHT),
            },
        },
        wgpu::Extent3d {
            width: WIDTH,
            height: HEIGHT,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([encoder.finish()]);
    pass.readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    gpu.device.poll(wgpu::PollType::wait_indefinitely()).expect("readback completes");
    let pixels = {
        let data = pass.readback.slice(..).get_mapped_range().expect("readback mapped");
        data.as_chunks::<8>()
            .0
            .iter()
            .map(|texel| {
                let channel = |i: usize| half_to_f32(u16::from_le_bytes([texel[i * 2], texel[i * 2 + 1]]));
                [channel(0), channel(1), channel(2), channel(3)]
            })
            .collect()
    };
    pass.readback.unmap();
    (pixels, elapsed)
}

fn half_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = ((h >> 10) & 0x1f) as i32;
    let mantissa = (h & 0x3ff) as f32 / 1024.0;
    sign * match exponent {
        0 => mantissa * 2f32.powi(-14),
        31 => f32::INFINITY,
        e => (1.0 + mantissa) * 2f32.powi(e - 15),
    }
}

// ── Picture ──────────────────────────────────────────────────────────────────

/// A plain sky to lay the clouds over: blue above, pale at the horizon, both
/// dimmed and coloured by the same transfer the clouds got, and a glow round
/// the light. Stands in for the engine's atmosphere, which this test has not
/// got.
fn sky(dir: Vec3, toward_light: Vec3, transfer: &SkyTransfer, power: f32) -> Vec3 {
    if dir.y < 0.0 {
        return Vec3::new(0.08, 0.1, 0.09) * power * transfer.zenith.max_element().min(1.0);
    }
    let zenith = Vec3::new(0.10, 0.23, 0.55) * transfer.zenith;
    let bearing = Vec2::new(dir.x, dir.z).normalize_or_zero()
        .dot(Vec2::new(toward_light.x, toward_light.z).normalize_or_zero());
    let horizon = Vec3::new(0.50, 0.66, 0.86)
        * transfer.horizon_away.lerp(transfer.horizon_sunward, 0.5 + 0.5 * bearing);
    let t = (1.0 - dir.y).powf(4.0);
    let glow = dir.dot(toward_light).max(0.0).powf(64.0) * 2.0 + dir.dot(toward_light).max(0.0).powf(2000.0) * 60.0;
    // A clear sky is about a third as bright as a sunlit cloud; the 4.5 puts
    // this one there against the clouds' authored scale.
    (zenith.lerp(horizon, t) * 4.5 + transfer.sun * glow) * power
}

fn tonemap(c: Vec3) -> [u8; 3] {
    // Narkowicz's fit to the ACES filmic curve, then sRGB.
    let film = |x: f32| {
        let x = x.max(0.0) * 0.22;
        ((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0.0, 1.0)
    };
    let srgb = |x: f32| {
        let v = if x <= 0.0031308 { x * 12.92 } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
        (v * 255.0 + 0.5) as u8
    };
    [srgb(film(c.x)), srgb(film(c.y)), srgb(film(c.z))]
}

/// A PNG with its pixels stored, not compressed: no dependency, and these are
/// read by eye a handful at a time.
fn write_png(path: &std::path::Path, rgb: &[u8]) {
    fn crc(bytes: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &byte in bytes {
            crc ^= byte as u32;
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & (!(crc & 1)).wrapping_add(1));
            }
        }
        !crc
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend(data);
        out.extend(&body);
        out.extend(crc(&body).to_be_bytes());
    }

    // Each scanline is prefixed by its filter type, 0 for none.
    let mut raw = Vec::with_capacity(rgb.len() + HEIGHT as usize);
    for row in rgb.as_chunks::<{ WIDTH as usize * 3 }>().0 {
        raw.push(0);
        raw.extend(row);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    let mut zlib = vec![0x78, 0x01];
    let mut blocks = raw.chunks(65535).peekable();
    while let Some(block) = blocks.next() {
        zlib.push(blocks.peek().is_none() as u8);
        zlib.extend((block.len() as u16).to_le_bytes());
        zlib.extend((!(block.len() as u16)).to_le_bytes());
        zlib.extend(block);
    }
    zlib.extend(((b << 16) | a).to_be_bytes());

    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    let mut header = Vec::new();
    header.extend(WIDTH.to_be_bytes());
    header.extend(HEIGHT.to_be_bytes());
    header.extend([8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &zlib);
    chunk(&mut out, b"IEND", &[]);
    std::fs::write(path, out).expect("frame written");
}

/// The tent `composite.wesl` lays over the marched texels, as it falls at a
/// texel's centre: a quarter, a half and a quarter along each axis.
fn composite_filter(coverage: &[f32]) -> Vec<f32> {
    let (w, h) = (WIDTH as i32, HEIGHT as i32);
    let at = |x: i32, y: i32| coverage[(y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) as usize];
    let mut out = Vec::with_capacity(coverage.len());
    for y in 0..h {
        for x in 0..w {
            let mut sum = 0.0;
            for (dy, wy) in [(-1, 0.25), (0, 0.5), (1, 0.25)] {
                for (dx, wx) in [(-1, 0.25), (0, 0.5), (1, 0.25)] {
                    sum += at(x + dx, y + dy) * wx * wy;
                }
            }
            out.push(sum);
        }
    }
    out
}

fn frames_dir() -> PathBuf {
    let dir = std::env::var_os("RENZORA_CLOUD_FRAMES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/cloud-frames"));
    std::fs::create_dir_all(&dir).expect("frames directory");
    dir
}

#[test]
#[ignore = "needs a GPU and writes PNG files; see the module docs"]
fn render_reference_frames() {
    let Some(gpu) = gpu() else {
        println!("no GPU adapter: nothing rendered");
        return;
    };
    let noise = bake(&gpu);
    let pass = march_pipeline(&gpu);
    let dir = frames_dir();
    let only = std::env::var("RENZORA_CLOUD_SHOT").ok();

    for shot in shots() {
        if only.as_ref().is_some_and(|name| !shot.name.contains(name.as_str())) {
            continue;
        }
        let (uniform, transfer) = uniform_for(&shot);
        let camera = Camera::new(&shot);
        // One sample a pixel is what a frame costs; eight is what the temporal
        // AA settles on.
        let (first, one_sample_ms) = march(&gpu, &pass, &noise, &uniform, &camera, 1, 0);
        let (second, _) = march(&gpu, &pass, &noise, &uniform, &camera, 1, 1);
        let (pixels, _) = march(&gpu, &pass, &noise, &uniform, &camera, 8, 0);

        // How much one frame disagrees with the next where there is cloud at
        // all: the share of cloud pixels whose coverage moved by more than a
        // tenth. This is what reads as edges jumping, and the temporal AA is
        // all that hides it.
        //
        // Measured after the composite's filter, which is what reaches the
        // screen; `raw` is the march alone.
        let jumps = |first: &[f32], second: &[f32]| {
            let (mut cloudy, mut jumped) = (0u32, 0u32);
            for (a, b) in first.iter().zip(second) {
                if a.max(*b) > 0.02 {
                    cloudy += 1;
                    jumped += ((a - b).abs() > 0.1) as u32;
                }
            }
            jumped as f32 / cloudy.max(1) as f32 * 100.0
        };
        let coverage = |frame: &[[f32; 4]]| frame.iter().map(|c| c[3]).collect::<Vec<f32>>();
        let (first_a, second_a) = (coverage(&first), coverage(&second));
        let raw = jumps(&first_a, &second_a);
        let flicker = jumps(&composite_filter(&first_a), &composite_filter(&second_a));
        // Where it jumps: the cloud in grey, the change between the two
        // frames in red. Only written when asked for, by `RENZORA_CLOUD_JUMPS`.
        if std::env::var_os("RENZORA_CLOUD_JUMPS").is_some() {
            let mut map = Vec::with_capacity((WIDTH * HEIGHT * 3) as usize);
            for (a, b) in first.iter().zip(&second) {
                let grey = (a[3].clamp(0.0, 1.0) * 110.0) as u8;
                let change = ((a[3] - b[3]).abs() * 4.0).clamp(0.0, 1.0);
                map.extend([grey.max((change * 255.0) as u8), grey, grey]);
            }
            write_png(&dir.join(format!("{}_jumps.png", shot.name)), &map);
        }

        let toward_light = direction(shot.light_elevation, shot.light_azimuth);
        let power = shot.illuminance / 40_000.0 * shot.exposure;
        let mut rgb = Vec::with_capacity((WIDTH * HEIGHT * 3) as usize);
        let mut covered = 0.0;
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let c = pixels[(y * WIDTH + x) as usize];
                covered += c[3];
                let behind = sky(camera.ray(x, y), toward_light, &transfer, power);
                let lit = behind * (1.0 - c[3]) + Vec3::new(c[0], c[1], c[2]) * shot.exposure;
                rgb.extend(tonemap(lit));
            }
        }
        write_png(&dir.join(format!("{}.png", shot.name)), &rgb);
        println!(
            "{}: {:.2} ms at {WIDTH}x{HEIGHT}, {:.0}% covered, {flicker:.2}% of cloud jumps between frames ({raw:.1}% unfiltered)",
            shot.name,
            one_sample_ms,
            covered / (WIDTH * HEIGHT) as f32 * 100.0
        );
    }
    println!("frames in {}", dir.display());
}
