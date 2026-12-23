//! The Prepare timeline: a slider over the toolpath index and a Play
//! button. Only the toolpaths up to the index are drawn. Layout has none.
//!
//! In Simulate the timeline runs over the simulation instead: a slider
//! over the head's travel in mm ([`SimClock`]). At 1x it plays the job in
//! its estimated time on the plotter (or at [`SIM_RATE_MM_S`] without an
//! estimate), times the chosen speed.

use egui::Ui;

use super::icons::Icon;
use super::theme::Tokens;
use super::{IconLook, icon_button, metrics, settings::set_name};

/// Shortest and longest playback of a whole job, in seconds.
const PLAY_MIN_S: f64 = 2.0;
const PLAY_MAX_S: f64 = 10.0;
/// Toolpaths per second while that fits the limits above.
const PLAY_RATE: f64 = 6.0;

/// Where the timeline stands.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Timeline {
    /// How many toolpaths are drawn, `0..=total`.
    pub index: usize,
    /// Toolpaths of the current plan.
    pub total: usize,
    /// How many of them, at the start, are drawn and played but are no path
    /// of the design: the alignment cut.
    pub uncounted: usize,
    /// While playing: the frame time and index playback started at.
    pub playing: Option<(f64, usize)>,
}

impl Timeline {
    /// A new plan: show all of it and stop playing.
    pub fn reset(&mut self, total: usize) {
        *self = Self {
            index: total,
            total,
            uncounted: 0,
            playing: None,
        };
    }

    /// "2 of 5", in paths of the design.
    pub fn count_text(&self) -> String {
        let paths = |n: usize| n.saturating_sub(self.uncounted);
        format!("{} of {}", paths(self.visible()), paths(self.total))
    }

    /// The number of toolpaths to draw.
    pub fn visible(&self) -> usize {
        self.index.min(self.total)
    }

    /// Toolpaths per second, so a whole job plays in 2 to 10 seconds.
    fn rate(&self) -> f64 {
        let n = self.total.max(1) as f64;
        let seconds = (n / PLAY_RATE).clamp(PLAY_MIN_S, PLAY_MAX_S);
        n / seconds
    }

    /// Starts playing at `now` (seconds); from the start if at the end.
    pub fn play(&mut self, now: f64) {
        if self.index >= self.total {
            self.index = 0;
        }
        self.playing = Some((now, self.index));
    }

    /// Moves the index on while playing. Returns true while it plays.
    pub fn tick(&mut self, now: f64) -> bool {
        let Some((start, from)) = self.playing else {
            return false;
        };
        let steps = ((now - start).max(0.0) * self.rate()).floor() as usize;
        self.index = (from + steps).min(self.total);
        if self.index >= self.total {
            self.playing = None;
        }
        self.playing.is_some()
    }
}

/// The button beside Play that opens the knife simulator, and its card.
pub const SIMULATE: &str = "Simulate";
pub const SIMULATE_CARD: &str = "Opens the knife simulator: it plays the job with a model of the real blade and shows where the tip strays from your line. Nothing is cut and nothing changes. Back to the job or Esc closes it.";

/// Why Simulate (and View > Simulation) is dimmed on an empty document.
pub const NOTHING_TO_SIMULATE: &str = "The document is empty, so there is nothing to simulate. Import a design or open a sample first.";

/// The timeline row at the bottom of the Prepare workspace, with Simulate on
/// its right (dimmed with its reason on an `empty` document). Returns true
/// when Simulate was clicked.
pub fn show(ui: &mut Ui, tl: &mut Timeline, empty: bool, t: &Tokens) -> bool {
    let mut simulate = false;
    let now = ui.input(|i| i.time);
    if tl.tick(now) {
        ui.ctx().request_repaint();
    }
    ui.horizontal(|ui| {
        let has = tl.total > 0;
        if tl.playing.is_some() {
            let r = icon_button(ui, Icon::Close, IconLook::Boxed, STOP, STOP_CARD, None);
            if r.clicked() {
                tl.playing = None;
            }
        } else {
            let why = (!has).then_some(PLAN_NOTHING);
            let r = icon_button(ui, Icon::Play, IconLook::Boxed, "Play", PLAN_PLAY_CARD, why);
            if r.clicked() {
                tl.play(now);
                ui.ctx().request_repaint();
            }
        }
        // From the right: Simulate, the count, then the slider in the
        // room that is left.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let why = empty.then_some(NOTHING_TO_SIMULATE);
            let b = ui.add_enabled(why.is_none(), egui::Button::new(SIMULATE));
            super::groups::card(&b, SIMULATE, SIMULATE_CARD, why, false);
            simulate = b.clicked();
            ui.label(egui::RichText::new(tl.count_text()).color(t.text_dim));
            let mut index = tl.visible();
            ui.spacing_mut().slider_width =
                (ui.available_width() - ui.spacing().item_spacing.x).max(metrics::CONTROL);
            let resp = ui.add_enabled(
                has,
                egui::Slider::new(&mut index, 0..=tl.total.max(1)).show_value(false),
            );
            set_name(ui, &resp, "Toolpath");
            let why = (!has).then_some(PLAN_NOTHING);
            super::groups::card(&resp, "Toolpath", PLAN_SLIDER_CARD, why, false);
            if resp.changed() {
                tl.index = index.min(tl.total);
                tl.playing = None;
            }
        });
    });
    simulate
}

/// The button that stops the playback, in both timelines: never just
/// "Stop", which in Jobs stops the job. Its hover card.
pub const STOP: &str = "Stop playback";
pub const STOP_CARD: &str =
    "Stops the playback where it is. Only the picture stops: a job that runs goes on.";
/// The hover card of Play under the cut plan.
pub const PLAN_PLAY_CARD: &str = "Plays the cut order: the paths show one after the other, the way the knife cuts them. It starts over when it is at the end.";
/// The hover card of the slider under the cut plan.
pub const PLAN_SLIDER_CARD: &str = "Shows the plan up to one path: drag it to see what is cut when. The number beside it counts the paths.";
/// Why Play and the slider under the cut plan are dimmed.
pub const PLAN_NOTHING: &str = "Nothing to play yet: there is no path to cut.";

/// Head travel per second of playback at 1x when the run has no usable
/// time estimate, mm.
pub const SIM_RATE_MM_S: f64 = 50.0;

/// The playback speeds of the simulation.
pub const SIM_SPEEDS: [f64; 3] = [0.25, 1.0, 4.0];

/// The hover card of the simulation time slider.
pub const SIM_SLIDER_CARD: &str = "Drag to move the head along the job. Everything up to this point is drawn: the head's path in thin grey and the blade tip in green, amber or red. The clock beside it says how far into the job that is.";
/// The hover card of the speed buttons.
pub const SIM_SPEED_CARD: &str = "How fast Play runs. At 1x the whole job takes about as long here as on the plotter. The head moves at one even speed, so it does not show where the plotter slows down at corners. The time is an estimate until the plotter is measured. Slow it to 0.25x to watch a corner, speed it up to 4x for a big job.";
/// The hover card of Play in Simulate.
pub const SIM_PLAY_CARD: &str = "Plays the cut from the start, the head and the blade tip as they move. It starts over when it is at the end.";
/// The hover card of the time slider in firmware mode, where the sent
/// path plays.
pub const SENT_SLIDER_CARD: &str = "Drag to move the head along the path the plotter is sent. Everything up to this point is drawn: the cuts, and dotted the travel where the knife is up. The clock beside it says how far into the job that is.";
/// The hover card of Play in firmware mode.
pub const SENT_PLAY_CARD: &str = "Plays the path the plotter is sent, from the start: the cut order, the travel and each time the knife goes up and down. It starts over when it is at the end.";
/// The title of the clock beside the time slider.
pub const CLOCK_TITLE: &str = "Job time (estimate)";
/// The hover card of the clock beside the time slider.
pub const CLOCK_CARD: &str = "How far into the job the head is, and how long the whole job takes on the plotter, in minutes and seconds. The first number spreads the time evenly over the way of the head; the plotter takes more of it at corners and less on straight lines. It is an estimate from a rough speed model until the plotter is measured, so a real cut can be a bit faster or slower.";
/// The note while a send to the simulator plays.
pub const HOLODECK: &str = "Cutting on the holodeck...";
/// The hover card of [`HOLODECK`].
pub const HOLODECK_CARD: &str = "Your send to the Simulator is playing, and takes about as long as on the plotter. Nothing is cut, no material is used. When it reaches the end, a note says it is done. Stop playback or a drag on the time slider ends it quietly. The time is an estimate.";

/// Why the simulation timeline is dimmed.
pub const SIM_NOTHING: &str = "Nothing to play yet: the simulation has not finished.";

/// Where a send to the simulator stands in its playback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendPlay {
    /// The send landed; its run plays from 0 once it shows.
    Waiting,
    /// The run plays for the send.
    Playing,
    /// It played to the end: the toast is due.
    Done,
}

/// Where the simulation timeline stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SimClock {
    /// Head travel shown, mm, `0..=total_mm`.
    pub t_mm: f64,
    /// Head travel of the whole job, mm.
    pub total_mm: f64,
    /// The estimated time of the whole job on the plotter, seconds: 1x
    /// plays the job in this time.
    pub estimate_s: f64,
    /// The playback speed, one of [`SIM_SPEEDS`].
    pub speed: f64,
    /// While playing: the frame time and travel playback started at.
    pub playing: Option<(f64, f64)>,
    /// The playback of a send to the simulator, if one runs.
    pub send: Option<SendPlay>,
}

impl Default for SimClock {
    fn default() -> Self {
        Self {
            t_mm: 0.0,
            total_mm: 0.0,
            estimate_s: 0.0,
            speed: 1.0,
            playing: None,
            send: None,
        }
    }
}

impl SimClock {
    /// A new simulation of `total_mm` head travel that takes `estimate_s`
    /// seconds on the plotter: show all of it and stop playing. The speed
    /// stays, and so does a send that waits for its run, unless there is
    /// nothing to play; a send that played is replaced and says nothing.
    pub fn reset(&mut self, total_mm: f64, estimate_s: f64) {
        let send = match self.send {
            Some(SendPlay::Playing) => None,
            Some(SendPlay::Waiting) if total_mm.is_nan() || total_mm <= 0.0 => None,
            s => s,
        };
        *self = Self {
            t_mm: total_mm,
            total_mm,
            estimate_s,
            speed: self.speed,
            playing: None,
            send,
        };
    }

    /// Head travel per second at 1x: the whole job in its estimated time,
    /// or [`SIM_RATE_MM_S`] without a usable estimate.
    pub fn rate(&self) -> f64 {
        let rate = self.total_mm / self.estimate_s;
        if self.estimate_s.is_finite() && self.estimate_s > 0.0 && rate.is_finite() && rate > 0.0 {
            rate
        } else {
            SIM_RATE_MM_S
        }
    }

    /// The plotter's time up to the head's place, seconds: the whole time
    /// spread evenly over the travel, whatever the speed at a corner.
    pub fn elapsed_s(&self) -> f64 {
        self.t_mm.min(self.total_mm).max(0.0) / self.rate()
    }

    /// The plotter's time of the whole job, seconds.
    pub fn total_s(&self) -> f64 {
        self.total_mm.max(0.0) / self.rate()
    }

    /// Starts playing at `now` (seconds); from the start if at the end.
    pub fn play(&mut self, now: f64) {
        if self.t_mm >= self.total_mm {
            self.t_mm = 0.0;
        }
        self.playing = Some((now, self.t_mm));
    }

    /// Stops where it is; a send's playback ends quietly.
    pub fn stop(&mut self) {
        self.playing = None;
        self.drop_send();
    }

    /// A send to the simulator landed: its run plays from 0 as soon as it
    /// shows ([`Self::start_send`]), also when one plays already.
    pub fn play_send(&mut self) {
        self.send = Some(SendPlay::Waiting);
    }

    /// Starts the playback of a waiting send at `now`, from 0.
    pub fn start_send(&mut self, now: f64) {
        if self.send == Some(SendPlay::Waiting) {
            self.t_mm = 0.0;
            self.playing = Some((now, 0.0));
            self.send = Some(SendPlay::Playing);
        }
    }

    /// Forgets a send that waits or plays: its toast never comes. A
    /// finished one stays until it is taken.
    pub fn drop_send(&mut self) {
        if matches!(self.send, Some(SendPlay::Waiting | SendPlay::Playing)) {
            self.send = None;
        }
    }

    /// True while a send waits for its run or plays it.
    pub fn sending(&self) -> bool {
        matches!(self.send, Some(SendPlay::Waiting | SendPlay::Playing))
    }

    /// True once, when a send's playback reached the end by itself.
    pub fn take_send_done(&mut self) -> bool {
        if self.send == Some(SendPlay::Done) {
            self.send = None;
            true
        } else {
            false
        }
    }

    /// A new speed; playback goes on from where it is.
    pub fn set_speed(&mut self, speed: f64, now: f64) {
        self.speed = speed;
        if self.playing.is_some() {
            self.playing = Some((now, self.t_mm));
        }
    }

    /// Moves the time on while playing. Returns true while it plays.
    pub fn tick(&mut self, now: f64) -> bool {
        let Some((start, from)) = self.playing else {
            return false;
        };
        let t = from + (now - start).max(0.0) * self.rate() * self.speed;
        self.t_mm = t.min(self.total_mm);
        if self.t_mm >= self.total_mm {
            self.playing = None;
            if self.send == Some(SendPlay::Playing) {
                self.send = Some(SendPlay::Done);
            }
        }
        self.playing.is_some()
    }
}

/// A time as a clock reads it: "0:42", "2:10", or "1:02:03" past an hour.
pub fn clock_text(seconds: f64) -> String {
    let s = if seconds.is_finite() {
        seconds.max(0.0).round() as u64
    } else {
        0
    };
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// The speed's label: "0.25x".
pub fn speed_label(speed: f64) -> String {
    format!("{speed}x")
}

/// The timeline row of the Simulate stage. `has` is false while there is
/// nothing to play; `sent` plays the sent path (firmware mode). A send
/// that waits for its run starts playing here, from 0, once it shows.
pub fn show_sim(ui: &mut Ui, clock: &mut SimClock, has: bool, sent: bool, t: &Tokens) {
    let now = ui.input(|i| i.time);
    if has && clock.send == Some(SendPlay::Waiting) {
        clock.start_send(now);
    }
    if clock.tick(now) || clock.send == Some(SendPlay::Done) {
        ui.ctx().request_repaint();
    }
    let why = (!has).then_some(SIM_NOTHING);
    ui.horizontal(|ui| {
        if clock.playing.is_some() {
            let r = icon_button(ui, Icon::Close, IconLook::Boxed, STOP, STOP_CARD, None);
            if r.clicked() {
                clock.stop();
            }
        } else {
            let card = if sent { SENT_PLAY_CARD } else { SIM_PLAY_CARD };
            let r = icon_button(ui, Icon::Play, IconLook::Boxed, "Play", card, why);
            if r.clicked() {
                clock.play(now);
                ui.ctx().request_repaint();
            }
        }
        for speed in SIM_SPEEDS {
            let label = speed_label(speed);
            let r = ui.add_enabled(
                has,
                egui::Button::new(label.as_str()).selected(clock.speed == speed),
            );
            super::groups::card(&r, &format!("Speed {label}"), SIM_SPEED_CARD, why, false);
            set_name(ui, &r, &format!("Speed {label}"));
            if r.clicked() {
                clock.set_speed(speed, now);
            }
        }
        let holodeck = has && clock.send == Some(SendPlay::Playing);
        let room = metrics::TIMELINE_CLOCK_W
            + if holodeck {
                metrics::TIMELINE_NOTE_W
            } else {
                0.0
            };
        let mut at = clock.t_mm.min(clock.total_mm);
        ui.spacing_mut().slider_width = (ui.available_width() - room).max(120.0);
        let resp = ui.add_enabled(
            has,
            egui::Slider::new(&mut at, 0.0..=clock.total_mm.max(1.0)).show_value(false),
        );
        set_name(ui, &resp, "Time");
        let card = if sent {
            SENT_SLIDER_CARD
        } else {
            SIM_SLIDER_CARD
        };
        super::groups::card(&resp, "Time", card, why, false);
        if resp.changed() {
            clock.t_mm = at.min(clock.total_mm);
            clock.playing = None;
            clock.drop_send();
        }
        let text = if has {
            format!(
                "{} of {}",
                clock_text(clock.elapsed_s()),
                clock_text(clock.total_s())
            )
        } else {
            "Nothing to play".to_string()
        };
        let r = ui.add(
            egui::Label::new(egui::RichText::new(text).color(t.text_dim))
                .sense(egui::Sense::hover()),
        );
        super::groups::card(&r, CLOCK_TITLE, CLOCK_CARD, why, false);
        if holodeck {
            let r = ui.add(
                egui::Label::new(egui::RichText::new(HOLODECK).color(t.text_dim))
                    .sense(egui::Sense::hover()),
            );
            super::groups::card(&r, HOLODECK, HOLODECK_CARD, None, false);
            set_name(ui, &r, HOLODECK);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sim_clock_plays_a_run_in_its_estimated_time() {
        let mut c = SimClock::default();
        c.reset(500.0, 10.0);
        c.play(0.0);
        assert!(c.tick(5.0));
        assert!((c.t_mm - 250.0).abs() < 1e-9);
        assert!(c.tick(9.9));
        assert!(!c.tick(10.0));
        assert_eq!(c.t_mm, 500.0);
        // 2x plays it in half the time.
        c.set_speed(2.0, 0.0);
        c.play(0.0);
        assert!(c.tick(4.9));
        assert!(!c.tick(5.0));
        assert_eq!(c.t_mm, 500.0);
        // The clock reads in the plotter's time.
        c.t_mm = 210.0;
        assert!((c.elapsed_s() - 4.2).abs() < 1e-9);
        assert!((c.total_s() - 10.0).abs() < 1e-9);
    }

    #[test]
    fn sim_clock_without_an_estimate_plays_at_50_mm_per_second() {
        for estimate in [0.0, -3.0, f64::NAN, f64::INFINITY] {
            let mut c = SimClock::default();
            c.reset(500.0, estimate);
            c.play(0.0);
            assert!(c.tick(1.0), "{estimate}");
            assert!((c.t_mm - SIM_RATE_MM_S).abs() < 1e-9, "{estimate}");
            assert!((c.total_s() - 10.0).abs() < 1e-9, "{estimate}");
        }
        // Nothing to play: no division by zero.
        let mut c = SimClock::default();
        c.reset(0.0, 0.0);
        assert_eq!((c.elapsed_s(), c.total_s()), (0.0, 0.0));
    }

    #[test]
    fn clock_text_reads_like_a_clock() {
        assert_eq!(clock_text(0.0), "0:00");
        assert_eq!(clock_text(42.0), "0:42");
        assert_eq!(clock_text(130.0), "2:10");
        assert_eq!(clock_text(3723.0), "1:02:03");
        assert_eq!(clock_text(41.6), "0:42");
        assert_eq!(clock_text(f64::NAN), "0:00");
    }

    #[test]
    fn a_send_plays_from_the_start_once_its_run_is_there() {
        let mut c = SimClock::default();
        c.reset(100.0, 10.0);
        c.play(0.0);
        assert!(c.tick(5.0));
        // The send asks for its playback; the run lands a frame later.
        c.play_send();
        c.reset(500.0, 10.0);
        assert_eq!(c.send, Some(SendPlay::Waiting));
        assert!(c.sending());
        c.start_send(20.0);
        assert_eq!(c.playing, Some((20.0, 0.0)));
        assert_eq!(c.t_mm, 0.0);
        assert_eq!(c.send, Some(SendPlay::Playing));
        assert!(!c.take_send_done());
        // A new speed keeps it going.
        c.set_speed(4.0, 21.0);
        assert!(c.tick(22.0));
        assert!(!c.take_send_done());
        assert!(!c.tick(40.0));
        assert!(!c.sending());
        assert!(c.take_send_done());
        assert!(!c.take_send_done(), "once");
    }

    #[test]
    fn a_send_with_nothing_to_play_is_dropped() {
        for estimate in [0.0, 10.0] {
            let mut c = SimClock::default();
            c.play_send();
            c.reset(0.0, estimate);
            assert_eq!(c.send, None, "{estimate}");
        }
    }

    #[test]
    fn a_send_restarts_from_zero() {
        let mut c = SimClock::default();
        c.reset(500.0, 10.0);
        c.play_send();
        c.start_send(0.0);
        assert!(c.tick(5.0));
        c.play_send();
        c.start_send(6.0);
        assert_eq!((c.t_mm, c.playing), (0.0, Some((6.0, 0.0))));
    }

    #[test]
    fn a_send_playback_that_is_left_drops_its_end() {
        // Stopped, dragged, or a new run replaces it: no end to report.
        for how in 0..3 {
            let mut c = SimClock::default();
            c.reset(500.0, 10.0);
            c.play_send();
            c.start_send(0.0);
            assert!(c.tick(1.0));
            match how {
                0 => c.stop(),
                1 => c.drop_send(),
                _ => c.reset(500.0, 10.0),
            }
            assert_eq!(c.send, None, "{how}");
            c.play(2.0);
            assert!(!c.tick(100.0));
            assert!(!c.take_send_done(), "{how}");
        }
    }

    #[test]
    fn sim_clock_plays_at_50_mm_per_second_times_the_speed() {
        let mut c = SimClock::default();
        c.reset(200.0, 0.0);
        assert_eq!(c.t_mm, 200.0);
        c.play(10.0);
        assert_eq!(c.t_mm, 0.0);
        assert!(c.tick(11.0));
        assert!((c.t_mm - 50.0).abs() < 1e-9);
        c.set_speed(4.0, 11.0);
        assert!(c.tick(11.5));
        assert!((c.t_mm - 150.0).abs() < 1e-9);
        c.set_speed(0.25, 11.5);
        assert!(c.tick(12.5));
        assert!((c.t_mm - 162.5).abs() < 1e-9);
        assert!(!c.tick(100.0));
        assert_eq!(c.t_mm, 200.0);
        // A new simulation keeps the speed.
        c.reset(10.0, 0.0);
        assert_eq!((c.t_mm, c.speed), (10.0, 0.25));
    }

    #[test]
    fn play_runs_from_the_start_to_the_end() {
        let mut tl = Timeline::default();
        tl.reset(12);
        assert_eq!(tl.visible(), 12);
        tl.play(100.0);
        assert_eq!(tl.index, 0);
        assert!(tl.tick(100.5));
        assert_eq!(tl.index, 3);
        assert!(!tl.tick(103.0));
        assert_eq!(tl.index, 12);
        assert!(tl.playing.is_none());
    }

    #[test]
    fn a_new_plan_clamps_the_index() {
        let mut tl = Timeline::default();
        tl.reset(5);
        tl.index = 4;
        tl.total = 2;
        assert_eq!(tl.visible(), 2);
    }
}
