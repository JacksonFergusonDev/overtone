//! Decides how much a visualizer draws, so that every frame is on time.
//!
//! This is the one policy for all visualizers, which ask it on every frame.
//! Nothing in here touches the GPU or a clock, so the tests can feed it any
//! kind of computer.

/// What the display can show. Drawing more than this is wasted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Display {
    /// Most pictures it shows in a second.
    pub hz: f32,
    /// Real pixels for each pixel the system asks for, along a side. Below 1
    /// when the system draws everything larger and shrinks it to fit, as
    /// macOS does for its "More Space" sizes.
    pub sharpness: f32,
}

impl Default for Display {
    fn default() -> Self {
        Self {
            hz: 60.0,
            sharpness: 1.0,
        }
    }
}

/// One step down in quality.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Step {
    /// The share of the picture's width and height to draw.
    pub pixels: f32,
    /// The share of everything else, such as particles.
    pub detail: f32,
    /// The share of the full GPU time this takes, at a guess. It only has to
    /// be close: a wrong guess means one more change.
    pub cost: f32,
}

const fn step(pixels: f32, detail: f32, cost: f32) -> Step {
    Step {
        pixels,
        detail,
        cost,
    }
}

/// For visualizers that can also draw less detail. The costs were measured on Particles.
pub const NATIVE: &[Step] = &[
    step(1.0, 1.0, 1.0),
    step(0.9, 0.75, 0.71),
    step(0.75, 0.45, 0.54),
    step(0.6, 0.22, 0.44),
];

/// For visualizers that spend nearly all their time on pixels, so the
/// picture's size is the only lever.
pub const PIXELS: &[Step] = &[
    step(1.0, 1.0, 1.0),
    step(0.85, 1.0, 0.72),
    step(0.7, 1.0, 0.49),
    step(0.5, 1.0, 0.25),
];

/// A quality, and how many of the display's pictures each frame stays up for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub step: usize,
    pub every: u32,
}

/// Seconds of frames to look at before judging them.
const WINDOW: f32 = 0.5;
/// Windows in a row that must be too slow before anything changes.
const SLOW_WINDOWS: u32 = 2;
/// Too slow: this share of the time between frames goes to drawing them.
const FULL: f32 = 0.95;
/// Too slow as well: this share of frames is late, for a GPU at least `BUSY`.
const LATE: f32 = 0.04;
/// With less to do than this, the GPU isn't what holds the frames up, and
/// drawing less wouldn't help.
const BUSY: f32 = 0.6;
/// How full to expect the GPU to be after stepping down, and after stepping
/// up. Far enough apart that one doesn't lead to the other.
const DOWN_TO: f32 = 0.9;
const UP_TO: f32 = 0.75;
/// Seconds of room to spare before stepping up.
const UP_WAIT: f32 = 5.0;
/// The same when nothing says whether there is room, or it looks tight: how
/// many times longer to wait before just trying.
const UNSURE: f32 = 3.0;
/// How much of a high load each window forgets.
const FADE: f32 = 0.1;
/// The fullest the GPU may get, as far as anyone can tell, for just trying.
const TRY_TO: f32 = 0.9;
/// Having to step down again doubles the wait, up to this. However the load
/// moves, the changes get rarer.
const LONGEST_WAIT: f32 = 160.0;
/// Seconds without having to step down that halve the wait again.
const FORGIVE: f32 = 300.0;
/// Seconds to ignore after a change, a resize, or a stall. Frames drawn the
/// old way are still on their way out, and the change itself takes a moment.
const SETTLE: f32 = 1.5;
/// A gap this long is a covered window or a slow disk, not a slow GPU.
const STALL: f32 = 0.25;
/// Pictures a second that still look like motion.
const FEWEST: f32 = 24.0;

/// What a stretch of frames looked like.
#[derive(Debug, Clone, Copy, Default)]
struct Window {
    time: f32,
    frames: u32,
    late: u32,
    work: f32,
    timed: u32,
}

/// Watches the frames of one visualizer and settles on a plan for it.
#[derive(Debug, Clone)]
pub struct Governor {
    steps: &'static [Step],
    hz: f32,
    /// Every plan worth using, best first. Each costs less than the last.
    plans: Vec<Plan>,
    at: usize,
    window: Window,
    slow: u32,
    settle: f32,
    /// Seconds without trouble, and about the highest load in the last few.
    calm: f32,
    peak: Option<f32>,
    wait: f32,
    /// Seconds since the last step down, and the plan the last step up came
    /// from if it was after that.
    held: f32,
    climbed: Option<usize>,
}

impl Governor {
    pub fn new(steps: &'static [Step], hz: f32) -> Self {
        let hz = sane(hz);
        Self {
            steps,
            hz,
            plans: plans(steps, hz),
            at: 0,
            window: Window::default(),
            slow: 0,
            settle: SETTLE,
            calm: 0.0,
            peak: None,
            wait: UP_WAIT,
            held: 0.0,
            climbed: None,
        }
    }

    pub fn plan(&self) -> Plan {
        self.plans[self.at]
    }

    pub fn step(&self) -> Step {
        self.steps[self.plan().step]
    }

    /// The cheapest step this governor can choose.
    pub fn lowest(&self) -> Step {
        self.steps[self.steps.len() - 1]
    }

    /// Aims for another rate, because the display changed. Keeps the quality
    /// and goes back to a frame for every picture.
    pub fn set_hz(&mut self, hz: f32) {
        let hz = sane(hz);
        if (hz - self.hz).abs() < 0.5 {
            return;
        }
        let step = self.plan().step;
        self.hz = hz;
        self.plans = plans(self.steps, hz);
        self.at = step;
        self.wait = UP_WAIT;
        self.climbed = None;
        self.disturb();
    }

    /// Forgets the last few frames and ignores the next few. Call this when
    /// something other than the GPU's load made them odd.
    pub fn disturb(&mut self) {
        self.window = Window::default();
        self.slow = 0;
        self.calm = 0.0;
        self.peak = None;
        self.settle = SETTLE;
    }

    /// Takes in one frame: the seconds since the last one, and those the GPU
    /// spent on a recent one where that is known. Returns whether the plan
    /// changed.
    pub fn frame(&mut self, interval: f32, work: Option<f32>) -> bool {
        let stalled = interval >= STALL && work.is_none_or(|work| work < interval / 2.0);
        if stalled || !interval.is_finite() || interval <= 0.0 {
            self.disturb();
            return false;
        }
        if self.settle > 0.0 {
            self.settle -= interval;
            return false;
        }
        let late = interval > self.period() + 0.5 / self.hz;
        let window = &mut self.window;
        window.time += interval;
        window.frames += 1;
        window.late += u32::from(late);
        if let Some(work) = work {
            window.work += work;
            window.timed += 1;
        }
        if window.time < WINDOW {
            return false;
        }
        let window = std::mem::take(&mut self.window);
        self.judge(window)
    }

    fn judge(&mut self, window: Window) -> bool {
        let before = self.at;
        self.held += window.time;
        if self.held > FORGIVE {
            self.held = 0.0;
            self.wait = (self.wait / 2.0).max(UP_WAIT);
        }
        let late = window.late as f32 / window.frames as f32 > LATE;
        let load = (window.timed > 0).then(|| window.work / window.timed as f32 / self.period());
        let too_slow = match load {
            Some(load) => load > FULL || (late && load > BUSY),
            None => late,
        };
        if too_slow {
            self.calm = 0.0;
            self.peak = None;
            self.slow += 1;
            if self.slow >= SLOW_WINDOWS {
                self.slow = 0;
                self.step_down(load);
            }
        } else {
            self.slow = 0;
            self.calm += window.time;
            self.peak = match (self.peak, load) {
                (Some(a), Some(b)) => Some(b.max(a + (b - a) * FADE)),
                (a, b) => a.or(b),
            };
            self.step_up(late);
        }
        if self.at == before {
            return false;
        }
        self.disturb();
        true
    }

    fn step_down(&mut self, load: Option<f32>) {
        // Late frames mean there is no room, whatever the GPU's clock says.
        let fits = load.map(|load| self.best(load.max(1.0), DOWN_TO));
        // Without a clock it can't tell how far to go, so it takes one step.
        let mut to = fits.unwrap_or(self.at + 1).max(self.at + 1);
        self.held = 0.0;
        if let Some(from) = self.climbed.take() {
            // That step up was a mistake. Go back, and wait longer next time.
            to = to.max(from);
            self.wait = (self.wait * 2.0).min(LONGEST_WAIT);
        }
        self.at = to.min(self.plans.len() - 1);
    }

    fn step_up(&mut self, late: bool) {
        if self.at == 0 || self.calm < self.wait {
            return;
        }
        let sure = self.peak.map(|peak| self.best(peak, UP_TO));
        let to = match sure {
            Some(to) if to < self.at => to,
            // A GPU with little to do slows itself down, so its frames take
            // longer than they need to and there may be more room than it
            // seems. The only way to know is to try.
            _ if self.calm >= self.wait * UNSURE
                && !late
                && self
                    .peak
                    .is_none_or(|peak| self.best(peak, TRY_TO) < self.at) =>
            {
                self.at - 1
            }
            _ => return,
        };
        self.climbed = Some(self.at);
        self.at = to;
    }

    /// The best plan that would fill the GPU up to `limit`, if the current
    /// one fills it to `load`.
    fn best(&self, load: f32, limit: f32) -> usize {
        let full = load / self.cost(self.at);
        (0..self.plans.len())
            .find(|&i| full * self.cost(i) <= limit)
            .unwrap_or(self.plans.len() - 1)
    }

    fn cost(&self, plan: usize) -> f32 {
        cost(self.steps, self.plans[plan])
    }

    /// Seconds between frames.
    pub fn period(&self) -> f32 {
        self.plan().every as f32 / self.hz
    }
}

fn sane(hz: f32) -> f32 {
    if hz.is_finite() && hz >= FEWEST {
        hz
    } else {
        Display::default().hz
    }
}

/// Share of the GPU's time `plan` takes, next to full quality at full rate.
fn cost(steps: &[Step], plan: Plan) -> f32 {
    steps[plan.step].cost / plan.every as f32
}

/// Lower quality comes first. Past that, frames stay up for two of the
/// display's pictures, or four: a steady slower rate looks better than one
/// that keeps missing. With that much more time, quality can come back a bit.
fn plans(steps: &[Step], hz: f32) -> Vec<Plan> {
    let mut plans: Vec<Plan> = Vec::new();
    for every in [1_u32, 2, 4] {
        if every > 1 && hz / (every as f32) < FEWEST {
            break;
        }
        for step in 0..steps.len() {
            let plan = Plan { step, every };
            if plans
                .last()
                .is_none_or(|last| cost(steps, plan) < 0.95 * cost(steps, *last))
            {
                plans.push(plan);
            }
        }
    }
    plans
}

/// How much to draw right now, on its way from one step to another.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level {
    pub pixels: f32,
    pub detail: f32,
    /// See [`Display`].
    pub sharpness: f32,
    /// How far past SDR white the brightest light may go: 1 unless the stage
    /// draws in extended range.
    pub headroom: f32,
}

impl Default for Level {
    fn default() -> Self {
        Self {
            pixels: 1.0,
            detail: 1.0,
            sharpness: 1.0,
            headroom: 1.0,
        }
    }
}

/// How fast a level changes, per second. Slow enough that nobody sees it.
const GLIDE: f32 = 0.6;
/// The picture's size changes in steps this big, because each one takes new
/// textures.
const PIXEL_STEP: f32 = 0.05;

impl Level {
    pub const fn at(step: Step, display: Display) -> Self {
        Self {
            pixels: step.pixels,
            detail: step.detail,
            sharpness: display.sharpness,
            headroom: 1.0,
        }
    }

    /// Moves toward `to` for `dt` seconds.
    pub fn glide(&mut self, to: Self, dt: f32) {
        let most = GLIDE * dt;
        self.pixels += (to.pixels - self.pixels).clamp(-most, most);
        self.detail += (to.detail - self.detail).clamp(-most, most);
        self.sharpness = to.sharpness;
    }

    /// The size to draw at for a target of `size`, whose short side never
    /// needs more than `most` pixels.
    pub fn picture(&self, size: [u32; 2], most: u32) -> [u32; 2] {
        let short = size[0].min(size[1]).max(1) as f32;
        let full = self.sharpness.min(most as f32 / short).min(1.0);
        let pixels = (self.pixels / PIXEL_STEP).round() * PIXEL_STEP;
        size.map(|side| {
            // A share of a side that fits in 32 bits, and never below 1.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let side = (side as f32 * full * pixels).round().max(1.0) as u32;
            side
        })
    }
}

/// Keeps one visualizer on time: its governor, the display it is on, and how
/// far it has come in changing its quality.
#[derive(Debug, Clone)]
pub struct Pace {
    governor: Governor,
    display: Display,
    level: Level,
    /// Seconds of GPU time the last frame took, where known.
    work: Option<f32>,
}

impl Pace {
    pub fn new(steps: &'static [Step], display: Display) -> Self {
        let governor = Governor::new(steps, display.hz);
        Self {
            level: Level::at(governor.step(), display),
            governor,
            display,
            work: None,
        }
    }

    /// Records the GPU time of a frame, in seconds.
    pub fn note(&mut self, work: Option<f32>) {
        self.work = work.or(self.work);
    }

    /// The GPU time of the last frame, in seconds, where known.
    pub fn work(&self) -> Option<f32> {
        self.work
    }

    /// The cheapest quality this visualizer's governor can choose.
    pub fn lowest(&self) -> Step {
        self.governor.lowest()
    }

    /// Follows the window to another display, or the display to another mode.
    pub fn set_display(&mut self, display: Display) {
        self.governor.set_hz(display.hz);
        self.display = display;
    }

    /// See [`Governor::disturb`].
    pub fn disturb(&mut self) {
        self.governor.disturb();
    }

    /// See [`Governor::frame`].
    pub fn frame(&mut self, interval: f32, work: Option<f32>) -> bool {
        self.governor.frame(interval, work)
    }

    /// What to draw next, `dt` seconds after the last call.
    pub fn level(&mut self, dt: f32) -> Level {
        self.level.glide(self.goal(), dt);
        self.level
    }

    /// What the quality is heading for.
    pub fn goal(&self) -> Level {
        Level::at(self.governor.step(), self.display)
    }

    /// How many of the display's pictures each frame stays up for.
    pub fn every(&self) -> u32 {
        self.governor.plan().every
    }

    /// Frames a second when all is well.
    pub fn rate(&self) -> f32 {
        self.display.hz / self.every() as f32
    }

    /// Whether `needed` seconds of GPU time for a frame fit where this
    /// visualizer is drawn, as while switching: it is not already drawing less
    /// than it could, and the time stays under where the governor aims to keep
    /// the GPU.
    pub fn fits(&self, needed: f32) -> bool {
        let plan = self.governor.plan();
        plan.step == 0 && plan.every == 1 && needed / self.governor.period() <= DOWN_TO
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_pictures_need_room_for_both() {
        let pace = Pace::new(NATIVE, Display::default());
        // A 60 Hz frame is 16.7 ms, and the governor aims for 90% of it.
        assert!(pace.fits(0.014));
        assert!(!pace.fits(0.016));
        // Already drawing less than it could: no room.
        let mut slow = Pace::new(NATIVE, Display::default());
        while !slow.frame(1.0 / 60.0, Some(0.030)) {}
        assert!(!slow.fits(0.001));
    }

    /// A computer whose GPU needs `full` seconds for a frame at full quality.
    struct Computer {
        full: f32,
        /// How much the time for a frame varies, as a share of it.
        noise: f32,
        /// Whether the GPU can measure its own time.
        clock: bool,
        seed: u32,
    }

    impl Computer {
        const fn new(full: f32) -> Self {
            Self {
                full,
                noise: 0.1,
                clock: true,
                seed: 1,
            }
        }

        /// From -1 to 1.
        fn random(&mut self) -> f32 {
            self.seed = self
                .seed
                .wrapping_mul(1_664_525)
                .wrapping_add(1_013_904_223);
            (self.seed >> 8) as f32 / 8_388_608.0 - 1.0
        }

        /// Draws for `seconds`, shown the way a display does it: each frame
        /// waits for the next refresh. Returns when the plan changed, and the
        /// share of frames that were late in the second half.
        fn run(&mut self, governor: &mut Governor, seconds: f32) -> (Vec<f32>, f32) {
            let hz = governor.hz;
            // Times are in refreshes. Two frames can be waiting to be shown.
            let (mut done, mut shown) = (0.0_f32, 0.0_f32);
            let (mut changes, mut late, mut frames) = (Vec::new(), 0, 0);
            while shown < seconds * hz {
                let every = governor.plan().every as f32;
                let cost = governor.step().cost;
                let work = self.full * cost * (1.0 + self.noise * self.random());
                done = done.max(shown - every) + work * hz;
                let next = (shown + every).max(done.ceil());
                let interval = (next - shown) / hz;
                shown = next;
                if shown > seconds * hz / 2.0 {
                    frames += 1;
                    late += u32::from(interval * hz > every + 0.5);
                }
                if governor.frame(interval, self.clock.then_some(work)) {
                    changes.push(shown / hz);
                }
            }
            (changes, late as f32 / frames as f32)
        }
    }

    #[test]
    fn plans_get_cheaper_and_never_look_like_a_slide_show() {
        for steps in [NATIVE, PIXELS] {
            for hz in [48.0, 60.0, 120.0, 144.0] {
                let plans = plans(steps, hz);
                assert_eq!(plans[0], Plan { step: 0, every: 1 });
                for pair in plans.windows(2) {
                    assert!(cost(steps, pair[1]) < cost(steps, pair[0]), "{pair:?}");
                }
                let slowest = plans.iter().map(|plan| plan.every).max().unwrap();
                assert!(hz / slowest as f32 >= FEWEST, "{hz}: 1 in {slowest}");
            }
        }
    }

    #[test]
    fn keeps_full_quality_while_there_is_room() {
        for hz in [60.0, 120.0] {
            for clock in [true, false] {
                let mut governor = Governor::new(NATIVE, hz);
                let mut computer = Computer::new(0.8 / hz);
                computer.clock = clock;
                let (changes, late) = computer.run(&mut governor, 120.0);
                assert!(changes.is_empty() && late < 0.01, "{changes:?}, {late}");
            }
        }
    }

    #[test]
    fn lowers_quality_when_the_gpu_is_overloaded() {
        // What Particles needs on a busy Mac: 33 frames a second.
        let mut governor = Governor::new(NATIVE, 60.0);
        let (changes, late) = Computer::new(1.0 / 33.0).run(&mut governor, 30.0);
        assert!(changes[0] < SETTLE + 1.5, "{changes:?}");
        assert_eq!(changes.len(), 1, "it knows how far to go: {changes:?}");
        assert!(late < 0.01, "{late} of the frames are late");
        assert_eq!(governor.plan().every, 1);
    }

    #[test]
    fn a_hiccup_changes_nothing() {
        let mut governor = Governor::new(NATIVE, 60.0);
        for frame in 1..60 * 120 {
            // A tenth of a second lost every three seconds, with the GPU
            // looking slow along with it.
            let (interval, work) = if frame % 180 == 0 {
                (0.1, 0.08)
            } else {
                (1.0 / 60.0, 0.013)
            };
            assert!(!governor.frame(interval, Some(work)), "frame {frame}");
        }
    }

    #[test]
    fn late_frames_dont_count_against_an_idle_gpu() {
        let mut governor = Governor::new(NATIVE, 60.0);
        for frame in 0..6000 {
            let interval = if frame % 3 == 0 { 2.0 } else { 1.0 } / 60.0;
            assert!(!governor.frame(interval, Some(0.004)), "frame {frame}");
        }
    }

    #[test]
    fn a_covered_window_changes_nothing() {
        let mut governor = Governor::new(PIXELS, 60.0);
        for _ in 0..200 {
            assert!(!governor.frame(1.0, None));
            assert!(!governor.frame(1.0 / 60.0, None));
            assert!(!governor.frame(f32::NAN, None));
        }
    }

    #[test]
    fn full_quality_comes_back_once_the_gpu_is_free() {
        for clock in [true, false] {
            let mut governor = Governor::new(NATIVE, 60.0);
            let mut computer = Computer::new(0.030);
            computer.clock = clock;
            computer.run(&mut governor, 20.0);
            assert!(governor.at > 0);
            computer.full = 0.008;
            let (changes, late) = computer.run(&mut governor, 120.0);
            assert_eq!(governor.at, 0, "{clock} {governor:?}");
            assert!(changes.len() <= 4 && late < 0.01, "{changes:?}, {late}");
        }
    }

    #[test]
    fn settles_at_any_load_without_going_back_and_forth() {
        for steps in [NATIVE, PIXELS] {
            for hz in [60.0, 120.0] {
                for clock in [true, false] {
                    for tenths in 5..60 {
                        let full = tenths as f32 / 10.0 / hz;
                        let mut governor = Governor::new(steps, hz);
                        let mut computer = Computer::new(full);
                        computer.clock = clock;
                        computer.run(&mut governor, 600.0);
                        let (changes, late) = computer.run(&mut governor, 600.0);
                        // It has to try now and then, but ever less often.
                        // A try that fails counts as two changes.
                        let most = if clock { 2 } else { 6 };
                        let what = format!("{hz} Hz, {tenths} tenths, clock {clock}");
                        assert!(changes.len() <= most, "{what}: {changes:?}");
                        let hopeless =
                            full * hz * cost(steps, *governor.plans.last().unwrap()) > 0.9;
                        assert!(hopeless || late < 0.05, "{what}: {late} late");
                    }
                }
            }
        }
    }

    #[test]
    fn settles_on_a_steady_slower_rate_when_nothing_else_helps() {
        let mut governor = Governor::new(NATIVE, 60.0);
        let (_, late) = Computer::new(0.045).run(&mut governor, 60.0);
        assert_eq!(governor.plan().every, 2);
        assert!(late < 0.01, "{late}");
    }

    #[test]
    fn follows_the_display() {
        let mut governor = Governor::new(NATIVE, 60.0);
        let mut computer = Computer::new(0.0115);
        let (changes, _) = computer.run(&mut governor, 30.0);
        assert!(changes.is_empty(), "fits 60 Hz: {changes:?}");
        governor.set_hz(120.0);
        let (changes, late) = computer.run(&mut governor, 30.0);
        assert_eq!(governor.plan(), Plan { step: 2, every: 1 }, "{changes:?}");
        assert!(late < 0.01, "{late}");
        governor.set_hz(60.0);
        computer.run(&mut governor, 30.0);
        assert_eq!(governor.at, 0);
        // A display that doesn't say counts as an ordinary one.
        governor.set_hz(0.0);
        assert_eq!(governor.plan(), Plan { step: 0, every: 1 });
    }

    #[test]
    fn quality_glides() {
        let mut pace = Pace::new(NATIVE, Display::default());
        let mut last = pace.level(0.0);
        assert_eq!(last, Level::default());
        while !pace.frame(1.0 / 60.0, Some(0.030)) {}
        for _ in 0..120 {
            let level = pace.level(1.0 / 60.0);
            assert!((last.detail - level.detail).abs() < 0.011);
            assert!((last.pixels - level.pixels).abs() < 0.011);
            last = level;
        }
        assert_eq!(last, pace.goal());
    }

    #[test]
    fn draws_no_more_than_the_display_can_show() {
        // A 2560×1664 display set to show 3420×2224.
        let mut level = Level {
            sharpness: 2560.0 / 3420.0,
            ..Level::default()
        };
        assert_eq!(level.picture([3420, 2224], u32::MAX), [2560, 1665]);
        assert_eq!(level.picture([3420, 2224], 1112), [1710, 1112]);
        level.pixels = 0.5;
        assert_eq!(level.picture([3420, 2224], 1112), [855, 556]);
        assert_eq!(level.picture([1, 1], 1112), [1, 1]);
    }
}
