//! Three- and four-finger touchpad swipes, read from the touchpad's own contacts (touchpad.rs). Pure, so the rule is tested on the host.
//!
//! Windows runs its multi-finger gestures in Explorer. With Explorer's taskbar hidden, shell gestures (Task View, Show desktop,
//! Switch apps) stop working, so the bar recognizes them directly via Raw Input. A frame is the touching contacts at one moment,
//! each as (x, y) in 0..1 of the pad.

/// What a frame asks the bar to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    ShowDesktop,
    /// three-finger swipe up (when enabled)
    ThreeUp,
    /// four-finger swipe up (default: Task View / Multitasking View)
    FourUp,
    /// four-finger swipe down (default: Minimize all / Show desktop)
    FourDown,
    /// four-finger swipe left / right
    FourSide { back: bool },
    /// open the app switcher on the next window (`back`: the one before), like Alt+Tab / Alt+Shift+Tab
    Switch { back: bool },
    /// the fingers moved on by another step: select the next card (`back`: the one before)
    Step { back: bool },
    /// the fingers were lifted: switch to the selected window
    Commit,
    /// cancelled (e.g. a fourth finger landed while switching apps)
    Cancel,
}

/// Which gestures are enabled and the swipe threshold.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Allow {
    pub desktop: bool,
    pub switch: bool,
    pub three_up: bool,
    pub four_up: bool,
    pub four_down: bool,
    pub four_side: bool,
    pub threshold: f32,
}

impl Default for Allow {
    fn default() -> Self {
        Allow { desktop: false, switch: false, three_up: false, four_up: true, four_down: true, four_side: false, threshold: DOWN }
    }
}

impl Allow {
    /// `ThreeFingerSlideEnabled` under HKCU\...\PrecisionTouchPad: missing or 1 "Switch apps and show desktop" (the default),
    /// 2 "Switch desktops and show desktop" (left / right stay Windows'); 0 nothing, 3 audio, anything else a custom set,
    /// which Windows runs itself.
    pub(crate) fn from_slide_setting(v: Option<u32>) -> Allow {
        Allow { desktop: matches!(v, None | Some(1) | Some(2)), switch: matches!(v, None | Some(1)), three_up: false, four_up: false, four_down: false, four_side: false, threshold: DOWN }
    }

    pub(crate) fn with_extra(mut self, three_up: bool, four_up: bool, four_down: bool, four_side: bool, threshold: f32) -> Allow {
        self.three_up = three_up;
        self.four_up = four_up;
        self.four_down = four_down;
        self.four_side = four_side;
        self.threshold = threshold;
        self
    }
}

/// Default distance the fingers must travel, in parts of the pad, before the swipe counts.
pub(crate) const DOWN: f32 = 0.12;
/// After the switcher opened, how far the fingers travel sideways for each further card.
const STEP: f32 = 0.15;
/// Small movement window during which a 3-finger landing may upgrade to 4 fingers (staggered finger touchdown).
const UPGRADE_SLOP: f32 = 0.04;

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Idle,
    /// `count` (3 or 4) fingers down at this centroid; no direction yet
    Armed(u8, f32, f32),
    /// switching apps: the x where the last card was selected, and the finger count that started it (3 or 4)
    Switching(u8, f32),
    /// the gesture is decided (or is not ours): nothing more until every finger is lifted
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Tracker {
    state: State,
}

impl Default for Tracker {
    fn default() -> Self {
        Tracker { state: State::Idle }
    }
}

fn centroid(pts: &[(f32, f32)]) -> (f32, f32) {
    let n = pts.len() as f32;
    let (x, y) = pts.iter().fold((0.0, 0.0), |(ax, ay), &(x, y)| (ax + x, ay + y));
    (x / n, y / n)
}

impl Tracker {
    /// Feeds one frame of touching contacts; returns what the bar should do.
    pub(crate) fn frame(&mut self, pts: &[(f32, f32)], allow: Allow) -> Option<Act> {
        let th = allow.threshold.max(0.04);
        match (self.state, pts.len()) {
            (State::Switching(..), 0) => {
                self.state = State::Idle;
                return Some(Act::Commit);
            }
            (_, 0) => self.state = State::Idle,
            // 5+ fingers are not ours
            (State::Switching(..), n) if n >= 5 => {
                self.state = State::Done;
                return Some(Act::Cancel);
            }
            (_, n) if n >= 5 => self.state = State::Done,
            // Upgrade staggered 3 -> 4 finger touchdown before swipe triggers
            (State::Armed(3, x0, y0), 4) => {
                let (x, y) = centroid(pts);
                if (x - x0).abs() <= UPGRADE_SLOP && (y - y0).abs() <= UPGRADE_SLOP {
                    self.state = State::Armed(4, x, y);
                } else {
                    self.state = State::Done;
                }
            }
            // A fourth finger arriving mid-3-finger-switch cancels it
            (State::Switching(3, _), 4) => {
                self.state = State::Done;
                return Some(Act::Cancel);
            }
            (State::Idle, 3) => {
                let (x, y) = centroid(pts);
                self.state = State::Armed(3, x, y);
            }
            (State::Idle, 4) => {
                let (x, y) = centroid(pts);
                self.state = State::Armed(4, x, y);
            }
            (State::Armed(3, x0, y0), 3) => {
                let (x, y) = centroid(pts);
                let (dx, dy) = (x - x0, y - y0);
                if dy.abs() >= th && dy.abs() > dx.abs() {
                    self.state = State::Done;
                    // y grows downwards on the pad
                    if dy > 0.0 && allow.desktop {
                        return Some(Act::ShowDesktop);
                    }
                    if dy < 0.0 && allow.three_up {
                        return Some(Act::ThreeUp);
                    }
                } else if dx.abs() >= th && dx.abs() > dy.abs() {
                    if !allow.switch {
                        self.state = State::Done;
                    } else {
                        self.state = State::Switching(3, x);
                        return Some(Act::Switch { back: dx < 0.0 });
                    }
                }
            }
            (State::Armed(4, x0, y0), 4) => {
                let (x, y) = centroid(pts);
                let (dx, dy) = (x - x0, y - y0);
                if dy.abs() >= th && dy.abs() > dx.abs() {
                    self.state = State::Done;
                    if dy < 0.0 && allow.four_up {
                        return Some(Act::FourUp);
                    }
                    if dy > 0.0 && allow.four_down {
                        return Some(Act::FourDown);
                    }
                } else if dx.abs() >= th && dx.abs() > dy.abs() {
                    self.state = State::Done;
                    if allow.four_side {
                        return Some(Act::FourSide { back: dx < 0.0 });
                    }
                }
            }
            (State::Switching(n, x0), count) if count == n as usize => {
                let dx = centroid(pts).0 - x0;
                if dx.abs() >= STEP {
                    // one card per step, from where the last one was picked: going back and forth stays where the fingers are
                    self.state = State::Switching(n, x0 + STEP * dx.signum());
                    return Some(Act::Step { back: dx < 0.0 });
                }
            }
            // a finger lifted or landed for a frame (the pad reports such blips mid-swipe): keep the start point
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Allow = Allow { desktop: true, switch: true, three_up: false, four_up: false, four_down: false, four_side: false, threshold: DOWN };
    const FOUR: Allow = Allow { desktop: true, switch: true, three_up: true, four_up: true, four_down: true, four_side: true, threshold: DOWN };

    fn three(x: f32, y: f32) -> [(f32, f32); 3] {
        [(x - 0.1, y), (x, y + 0.02), (x + 0.1, y)]
    }

    fn four(x: f32, y: f32) -> [(f32, f32); 4] {
        [(x - 0.15, y), (x - 0.05, y + 0.01), (x + 0.05, y + 0.01), (x + 0.15, y)]
    }

    fn swipe(t: &mut Tracker, to: (f32, f32), allow: Allow) -> Vec<Act> {
        let mut out = vec![];
        for i in 0..=10 {
            let f = i as f32 / 10.0;
            out.extend(t.frame(&three(0.5 + to.0 * f, 0.4 + to.1 * f), allow));
        }
        out.extend(t.frame(&[], allow));
        out
    }

    fn swipe4(t: &mut Tracker, to: (f32, f32), allow: Allow) -> Vec<Act> {
        let mut out = vec![];
        for i in 0..=10 {
            let f = i as f32 / 10.0;
            out.extend(t.frame(&four(0.5 + to.0 * f, 0.5 + to.1 * f), allow));
        }
        out.extend(t.frame(&[], allow));
        out
    }

    #[test]
    fn three_finger_swipe_down_shows_the_desktop_once() {
        let mut t = Tracker::default();
        assert_eq!(swipe(&mut t, (0.0, 0.4), ALL), vec![Act::ShowDesktop]);
        // and again on the next swipe (desktop::toggle brings the windows back)
        assert_eq!(swipe(&mut t, (0.02, 0.3), ALL), vec![Act::ShowDesktop]);
    }

    #[test]
    fn four_finger_swipe_up_and_down_fire_once() {
        let mut t = Tracker::default();
        assert_eq!(swipe4(&mut t, (0.0, -0.35), FOUR), vec![Act::FourUp]);
        assert_eq!(swipe4(&mut t, (0.0, 0.35), FOUR), vec![Act::FourDown]);
        assert_eq!(swipe4(&mut t, (0.35, 0.0), FOUR), vec![Act::FourSide { back: false }]);
        assert_eq!(swipe4(&mut t, (-0.35, 0.0), FOUR), vec![Act::FourSide { back: true }]);
    }

    #[test]
    fn staggered_three_then_four_finger_landing_upgrades() {
        let mut t = Tracker::default();
        assert_eq!(t.frame(&three(0.5, 0.6), FOUR), None);
        assert_eq!(t.frame(&four(0.5, 0.6), FOUR), None);
        assert_eq!(t.frame(&four(0.5, 0.35), FOUR), Some(Act::FourUp));
        assert_eq!(t.frame(&[], FOUR), None);
    }

    #[test]
    fn up_short_and_still_do_nothing() {
        let mut t = Tracker::default();
        assert!(swipe(&mut t, (0.0, -0.3), ALL).is_empty()); // Task View: Windows' when three_up is false
        assert!(swipe(&mut t, (0.0, 0.05), ALL).is_empty()); // a three-finger tap barely moves
        assert!(swipe(&mut t, (0.0, 0.0), ALL).is_empty());
    }

    #[test]
    fn four_fingers_and_two_fingers_are_not_ours_when_disabled() {
        let mut t = Tracker::default();
        for i in 0..10 {
            assert_eq!(t.frame(&four(0.5, 0.3 + i as f32 * 0.05), ALL), None);
        }
        t.frame(&[], ALL);
        for i in 0..10 {
            assert_eq!(t.frame(&[(0.4, 0.3 + i as f32 * 0.05), (0.6, 0.3 + i as f32 * 0.05)], ALL), None); // scrolling
        }
    }

    #[test]
    fn a_fourth_finger_mid_gesture_hands_it_to_windows_when_disabled() {
        let mut t = Tracker::default();
        t.frame(&three(0.5, 0.3), ALL);
        t.frame(&four(0.5, 0.3), ALL);
        assert_eq!(t.frame(&three(0.5, 0.8), ALL), None);
    }

    #[test]
    fn a_one_frame_blip_keeps_the_start_point() {
        let mut t = Tracker::default();
        t.frame(&three(0.5, 0.3), ALL);
        t.frame(&[(0.4, 0.35), (0.5, 0.35)], ALL);
        assert_eq!(t.frame(&three(0.5, 0.5), ALL), Some(Act::ShowDesktop));
    }

    #[test]
    fn the_touchpad_setting_decides() {
        assert!(Allow::from_slide_setting(None).desktop);
        assert!(Allow::from_slide_setting(Some(1)).desktop);
        assert!(Allow::from_slide_setting(Some(2)).desktop);
        for off in [0, 3, 0xFFFF] {
            assert!(!Allow::from_slide_setting(Some(off)).desktop);
        }
        assert!(Allow::from_slide_setting(None).switch);
        assert!(Allow::from_slide_setting(Some(1)).switch);
        for off in [0, 2, 3, 0xFFFF] {
            assert!(!Allow::from_slide_setting(Some(off)).switch); // 2: left / right switch desktops, Windows does that
        }
        let mut t = Tracker::default();
        assert!(swipe(&mut t, (0.0, 0.4), Allow { four_up: false, four_down: false, ..Allow::default() }).is_empty());
        assert!(swipe(&mut t, (0.4, 0.0), Allow { four_up: false, four_down: false, ..Allow::default() }).is_empty());
    }

    #[test]
    fn a_sideways_swipe_opens_the_switcher_steps_and_switches_on_lift() {
        let mut t = Tracker::default();
        // 0.35 to the right: opens past 0.12 (next window), then one more card past another 0.15
        let acts = swipe(&mut t, (0.35, 0.0), ALL);
        assert_eq!(acts, vec![Act::Switch { back: false }, Act::Step { back: false }, Act::Commit]);
        let acts = swipe(&mut t, (-0.15, 0.02), ALL);
        assert_eq!(acts, vec![Act::Switch { back: true }, Act::Commit]);
    }

    #[test]
    fn moving_back_while_switching_steps_back() {
        let mut t = Tracker::default();
        t.frame(&three(0.5, 0.4), ALL);
        assert_eq!(t.frame(&three(0.65, 0.4), ALL), Some(Act::Switch { back: false }));
        assert_eq!(t.frame(&three(0.81, 0.4), ALL), Some(Act::Step { back: false }));
        assert_eq!(t.frame(&three(0.74, 0.4), ALL), None);
        assert_eq!(t.frame(&three(0.64, 0.4), ALL), Some(Act::Step { back: true }));
        assert_eq!(t.frame(&[(0.6, 0.4)], ALL), None); // fingers lifting one by one
        assert_eq!(t.frame(&[], ALL), Some(Act::Commit));
    }

    #[test]
    fn a_fourth_finger_while_switching_cancels() {
        let mut t = Tracker::default();
        t.frame(&three(0.5, 0.4), ALL);
        assert_eq!(t.frame(&three(0.7, 0.4), ALL), Some(Act::Switch { back: false }));
        assert_eq!(t.frame(&four(0.5, 0.4), ALL), Some(Act::Cancel));
        assert_eq!(t.frame(&[], ALL), None);
    }
}
