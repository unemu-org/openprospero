// SPDX-License-Identifier: BSD-2-Clause
//! Keyboard policy for the admitted opgpu input revision-1 buttons.
use opgpu_vhost::pad::{Source, State};
pub const HELP: &str = "--pad-input keyboard requires --window; arrows=D-pad, Enter/X=cross, Backspace/C=circle, Escape/P=PS, F8=attach, F9=detach; first mapped press attaches, focus loss releases.";

#[derive(Clone, Copy)]
pub enum Key {
    Up,
    Right,
    Down,
    Left,
    Enter,
    X,
    Backspace,
    C,
    Escape,
    P,
    Attach,
    Detach,
}
impl Key {
    fn index(self) -> u32 {
        self as u32
    }
    fn button(self) -> u32 {
        match self {
            Self::Up => 0x10,
            Self::Right => 0x20,
            Self::Down => 0x40,
            Self::Left => 0x80,
            Self::Enter | Self::X => 0x4000,
            Self::Backspace | Self::C => 0x2000,
            Self::Escape | Self::P => 0x80000000,
            Self::Attach | Self::Detach => 0,
        }
    }
}
pub struct Keyboard {
    source: Source,
    pressed: u32,
    attached: bool,
}
impl Keyboard {
    pub fn new(source: Source) -> Self {
        Self {
            source,
            pressed: 0,
            attached: false,
        }
    }
    pub fn key(&mut self, key: Key, down: bool) {
        let bit = 1 << key.index();
        if (self.pressed & bit != 0) == down {
            return;
        } // repeat/duplicate release
        if down {
            self.pressed |= bit;
        } else {
            self.pressed &= !bit;
        }
        if matches!(key, Key::Detach) && down {
            self.disconnect();
            return;
        }
        if down && (key.button() != 0 || matches!(key, Key::Attach)) && !self.attached {
            self.attached = true;
            self.source.publish(State {
                attached: true,
                buttons: 0,
            });
        }
        let buttons = [
            Key::Up,
            Key::Right,
            Key::Down,
            Key::Left,
            Key::Enter,
            Key::X,
            Key::Backspace,
            Key::C,
            Key::Escape,
            Key::P,
        ]
        .into_iter()
        .filter(|k| self.pressed & (1 << k.index()) != 0)
        .fold(0, |b, k| b | k.button());
        if self.attached {
            self.source.publish(State {
                attached: true,
                buttons,
            });
        }
    }
    pub fn release(&mut self) {
        self.pressed = 0;
        self.source.publish(State {
            attached: self.attached,
            buttons: 0,
        });
    }
    pub fn disconnect(&mut self) {
        self.attached = false;
        self.release();
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        self.disconnect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapped_keys_attach_and_publish_public_buttons() {
        for (key, buttons) in [
            (Key::Up, 0x10),
            (Key::Right, 0x20),
            (Key::Down, 0x40),
            (Key::Left, 0x80),
            (Key::Enter, 0x4000),
            (Key::X, 0x4000),
            (Key::Backspace, 0x2000),
            (Key::C, 0x2000),
            (Key::Escape, 0x80000000),
            (Key::P, 0x80000000),
        ] {
            let source = Source::default();
            let mut keyboard = Keyboard::new(source.clone());
            keyboard.key(key, true);
            assert_eq!(
                source.snapshot(),
                State {
                    attached: true,
                    buttons
                }
            );
            keyboard.key(key, false);
            assert_eq!(
                source.snapshot(),
                State {
                    attached: true,
                    buttons: 0
                }
            );
        }
    }

    #[test]
    fn aliases_repeat_focus_detach_and_close_preserve_edges() {
        let source = Source::default();
        let mut keyboard = Keyboard::new(source.clone());
        keyboard.key(Key::X, false); // an unmatched release cannot attach
        assert_eq!(source.snapshot(), State::default());
        keyboard.key(Key::Attach, true);
        assert_eq!(
            source.snapshot(),
            State {
                attached: true,
                buttons: 0
            }
        );
        keyboard.key(Key::X, true);
        for _ in 0..256 {
            keyboard.key(Key::X, true);
        } // no FIFO overflow
        keyboard.key(Key::Enter, true);
        keyboard.key(Key::X, false);
        assert_eq!(source.snapshot().buttons, 0x4000);
        keyboard.key(Key::P, true);
        assert_eq!(source.snapshot().buttons, 0x80004000);
        keyboard.release(); // focus loss
        assert_eq!(
            source.snapshot(),
            State {
                attached: true,
                buttons: 0
            }
        );
        keyboard.key(Key::Enter, false);
        assert_eq!(source.snapshot().buttons, 0);
        keyboard.key(Key::Detach, true);
        assert_eq!(source.snapshot(), State::default());
        keyboard.key(Key::P, true); // new press reattaches
        assert_eq!(source.snapshot().buttons, 0x80000000);
        keyboard.disconnect(); // window close
        assert_eq!(source.snapshot(), State::default());
        keyboard.key(Key::Up, true);
        drop(keyboard); // error/teardown also disconnects
        assert_eq!(source.snapshot(), State::default());
    }
}
