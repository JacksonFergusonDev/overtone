//! Measures what keeping a visualizer ready costs in memory, and what not
//! keeping it costs in time, on macOS.
//!
//! `memory <scene>[,<scene>...] [WIDTHxHEIGHT]`
//!
//! For the visualizers named, built side by side in one process: the process's
//! memory with them drawing at full size, with their pictures shrunk to
//! almost nothing, and once they are dropped. Also how long the first frame
//! takes after each. Run one scene per process, since the GPU driver keeps
//! some memory of whatever ran before.

mod shared;

use std::process::Command;
use std::time::{Duration, Instant};

use overtone_visualizer::frame::Frame;
use overtone_visualizer::music::Conductor;
use shared::{Choice, Options, Scene};

const STEP: f32 = 1.0 / 60.0;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;
/// Small enough to cost nothing, large enough for every bloom level.
const SMALL: (u32, u32) = (64, 64);

struct Bench {
    device: wgpu::Device,
    queue: wgpu::Queue,
    target: wgpu::Texture,
    conductor: Conductor,
    frame: Frame,
}

impl Bench {
    /// Draws one frame and waits for the GPU to finish it.
    fn draw(&mut self, scene: &mut Scene, target: &wgpu::TextureView) {
        self.frame.position += STEP;
        let beat = self.conductor.step(STEP, &self.frame);
        scene.update(STEP, &self.conductor.moment(&self.frame, &beat));
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        scene.render(&self.queue, &mut encoder, target);
        self.queue.submit([encoder.finish()]);
        self.wait();
    }

    fn wait(&self) {
        if let Err(err) = self.device.poll(wgpu::PollType::wait_indefinitely()) {
            eprintln!("error: the GPU stopped answering: {err}");
            std::process::exit(1);
        }
    }

    fn view(&self) -> wgpu::TextureView {
        self.target
            .create_view(&wgpu::TextureViewDescriptor::default())
    }

    /// The process's memory in MB once things settle, the GPU's included.
    fn memory(&self) -> f64 {
        self.wait();
        std::thread::sleep(Duration::from_millis(1500));
        footprint().unwrap_or_else(|| {
            eprintln!("error: could not read the output of `footprint`");
            std::process::exit(1);
        })
    }
}

/// What macOS counts against this process, in MB.
fn footprint() -> Option<f64> {
    let output = Command::new("/usr/bin/footprint")
        .args(["-f", "bytes", &std::process::id().to_string()])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let (_, rest) = text.split_once("Footprint: ")?;
    let bytes: f64 = rest.split_whitespace().next()?.parse().ok()?;
    Some(bytes / 1e6)
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e3
}

fn main() {
    let mut args = std::env::args().skip(1);
    let names = args.next().unwrap_or_else(|| "particles".to_owned());
    let size = args
        .next()
        .and_then(|size| {
            let (width, height) = size.split_once('x')?;
            Some((width.parse().ok()?, height.parse().ok()?))
        })
        .unwrap_or((2560, 1720));
    let choices: Vec<Choice> = names
        .split(',')
        .map(|name| {
            let mut options = Options::default();
            options
                .take("--scene", name)
                .and_then(|_| options.choice())
                .unwrap_or_else(|err| {
                    eprintln!("error: {err}");
                    std::process::exit(2);
                })
        })
        .collect();

    let instance = wgpu::Instance::default();
    let (_adapter, device, queue) = shared::gpu(None, &instance);
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("target"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let mut bench = Bench {
        device,
        queue,
        target,
        conductor: Conductor::default(),
        frame: Frame {
            playing: true,
            duration: 200.0,
            momentary_lufs: -9.0,
            sub_bass: 0.6,
            bass: 0.5,
            mids: 0.4,
            highs: 0.3,
            ..Frame::default()
        },
    };
    let view = bench.view();
    let empty = bench.memory();

    // Building and the first frame, as a switch to one not kept would do.
    let build = |bench: &mut Bench, choice: Choice| {
        let started = Instant::now();
        let mut scene = choice.open(&bench.device, &bench.queue, FORMAT);
        scene.resize(&bench.device, size.0, size.1);
        bench.draw(&mut scene, &view);
        (scene, ms(started))
    };
    let settle = |bench: &mut Bench, scenes: &mut [Scene]| {
        for _ in 0..30 {
            for scene in &mut *scenes {
                bench.draw(scene, &view);
            }
        }
    };
    let mut scenes = Vec::new();
    let mut first = 0.0;
    for &choice in &choices {
        let (scene, took) = build(&mut bench, choice);
        scenes.push(scene);
        first += took;
    }
    settle(&mut bench, &mut scenes);
    let kept = bench.memory() - empty;

    for scene in &mut scenes {
        scene.resize(&bench.device, SMALL.0, SMALL.1);
    }
    let shrunk = bench.memory() - empty;
    let started = Instant::now();
    for scene in &mut scenes {
        scene.resize(&bench.device, size.0, size.1);
        bench.draw(scene, &view);
    }
    let regrown = ms(started);

    // An ordinary frame, to compare the times with.
    settle(&mut bench, &mut scenes);
    let started = Instant::now();
    settle(&mut bench, &mut scenes);
    let frame = ms(started) / 30.0;

    drop(scenes);
    let dropped = bench.memory() - empty;
    let mut rebuilt = 0.0;
    for &choice in &choices {
        let (_scene, took) = build(&mut bench, choice);
        rebuilt += took;
    }
    println!(
        "{names}: kept {kept:.0} MB, shrunk {shrunk:.0} MB, dropped {dropped:.0} MB | \
         first build {first:.0} ms, rebuilt {rebuilt:.0} ms, regrown {regrown:.0} ms, \
         ordinary frame {frame:.1} ms | empty process {empty:.0} MB"
    );
}
