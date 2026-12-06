use crate::idle::main_display_id;

const OFF_BELOW: f32 = 0.01;
const MIN_RESTORE: f32 = 0.1;
const INPUT_SLACK_SECS: f64 = 1.0;

#[link(name = "DisplayServices", kind = "framework")]
unsafe extern "C" {
    fn DisplayServicesGetBrightness(display: u32, out: *mut f32) -> i32;
    fn DisplayServicesSetBrightness(display: u32, value: f32) -> i32;
    fn DisplayServicesCanChangeBrightness(display: u32) -> bool;
}

pub fn can_change() -> bool {
    unsafe { DisplayServicesCanChangeBrightness(main_display_id()) }
}

pub fn get() -> Option<f32> {
    let mut value = 0.0_f32;
    let status = unsafe { DisplayServicesGetBrightness(main_display_id(), &mut value) };
    (status == 0).then_some(value)
}

pub fn set(value: f32) -> Result<(), String> {
    let status = unsafe { DisplayServicesSetBrightness(main_display_id(), value) };
    if status == 0 {
        Ok(())
    } else {
        Err(format!("DisplayServices returned {status}"))
    }
}

pub fn restore_target(from: f32) -> f32 {
    from.clamp(MIN_RESTORE, 1.0)
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Dim {
    from: f32,
    at: f64,
    idle_at: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    Hold,
    Restore(f32),
    Redim,
}

#[derive(Debug, Default)]
pub struct Dimmer {
    dimmed: Option<Dim>,
}

impl Dimmer {
    pub fn is_dimmed(&self) -> bool {
        self.dimmed.is_some()
    }

    pub fn restore_value(&self) -> Option<f32> {
        self.dimmed.map(|dim| restore_target(dim.from))
    }

    pub fn start(&mut self, now: f64, idle: f64, brightness: f32) -> f32 {
        let from = self.dimmed.map_or(brightness, |dim| dim.from);
        self.dimmed = Some(Dim {
            from,
            at: now,
            idle_at: idle,
        });
        from
    }

    pub fn clear(&mut self) {
        self.dimmed = None;
    }

    pub fn step(&self, now: f64, idle: f64, brightness: f32) -> Step {
        let Some(dim) = self.dimmed else {
            return Step::Hold;
        };
        let expected_idle = dim.idle_at + (now - dim.at);
        if idle < expected_idle - INPUT_SLACK_SECS {
            Step::Restore(restore_target(dim.from))
        } else if brightness > OFF_BELOW {
            Step::Redim
        } else {
            Step::Hold
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dimmed_at_100() -> Dimmer {
        let mut dimmer = Dimmer::default();
        assert_eq!(dimmer.start(100.0, 300.0, 0.7), 0.7);
        dimmer
    }

    #[test]
    fn holds_without_input() {
        assert_eq!(dimmed_at_100().step(110.0, 310.0, 0.0), Step::Hold);
    }

    #[test]
    fn restores_on_input_after_dim() {
        assert_eq!(dimmed_at_100().step(110.0, 2.0, 0.0), Step::Restore(0.7));
    }

    #[test]
    fn redims_when_brightness_rose() {
        assert_eq!(dimmed_at_100().step(110.0, 310.0, 0.4), Step::Redim);
    }

    #[test]
    fn input_wins_over_brightness_rise() {
        assert_eq!(dimmed_at_100().step(110.0, 2.0, 0.4), Step::Restore(0.7));
    }

    #[test]
    fn manual_dim_with_fresh_input_does_not_restore_itself() {
        let mut dimmer = Dimmer::default();
        dimmer.start(50.0, 0.2, 0.5);
        assert_eq!(dimmer.step(54.0, 4.2, 0.0), Step::Hold);
        assert_eq!(dimmer.step(54.0, 0.5, 0.0), Step::Restore(0.5));
    }

    #[test]
    fn nothing_to_do_when_not_dimmed() {
        assert_eq!(Dimmer::default().step(10.0, 0.0, 0.9), Step::Hold);
    }

    #[test]
    fn dimming_again_keeps_original_brightness() {
        let mut dimmer = dimmed_at_100();
        assert_eq!(dimmer.start(200.0, 5.0, 0.0), 0.7);
        assert_eq!(dimmer.restore_value(), Some(0.7));
    }

    #[test]
    fn clear_forgets_the_dim() {
        let mut dimmer = dimmed_at_100();
        dimmer.clear();
        assert!(!dimmer.is_dimmed());
        assert_eq!(dimmer.restore_value(), None);
    }

    #[test]
    fn restore_target_is_never_black() {
        assert_eq!(restore_target(0.0), MIN_RESTORE);
        assert_eq!(restore_target(0.6), 0.6);
        assert_eq!(restore_target(3.0), 1.0);
    }

    #[test]
    #[ignore = "touches the real display; run with --ignored"]
    fn setting_current_brightness_reads_back_equal() {
        if !can_change() {
            eprintln!("skipped: this display cannot change brightness");
            return;
        }
        let before = get().expect("read brightness");
        assert!(before > OFF_BELOW, "display is already dark");
        set(before).expect("set brightness");
        let after = get().expect("read brightness");
        assert!((after - before).abs() < 0.01, "{before} -> {after}");
    }
}
