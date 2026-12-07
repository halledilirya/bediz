//! The buttons the bar offers at each stage, and each one's face, name and key.

use bediz_core::markup::Tool;

use crate::event::MenuTexts;

const MARKUP: [&[Button]; 20] = [
    &[Button::Pen],
    &[Button::Highlighter],
    &[Button::Line],
    &[Button::Arrow],
    &[Button::Rectangle],
    &[Button::Ellipse],
    &[Button::Text],
    &[Button::Step],
    &[Button::Redact],
    &[Button::Blur],
    &[Button::Pixelate],
    &[Button::Colour],
    &[Button::Undo],
    &[Button::Redo],
    &[Button::Copy],
    &[Button::Pin],
    &[Button::ReadText],
    &[Button::Scroll],
    &[Button::Save],
    &[Button::Cancel],
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Ready,
    Recording,
    Markup,
    PictureMarkup,
    Scrolling,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Start = 1,
    Pause = 2,
    Resume = 3,
    Finish = 4,
    Restart = 5,
    Cancel = 6,
    Discard = 7,
    Lock = 8,
    Unlock = 9,
    Pen = 10,
    Highlighter = 11,
    Line = 12,
    Arrow = 13,
    Rectangle = 14,
    Ellipse = 15,
    Text = 16,
    Step = 17,
    Redact = 18,
    Blur = 19,
    Pixelate = 20,
    Colour = 21,
    Undo = 22,
    Redo = 23,
    Copy = 24,
    Save = 25,
    ReadText = 26,
    Pin = 27,
    Scroll = 28,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Face {
    Labelled,
    Square,
    Glyph(u16),
    Step,
    Swatch,
}

impl Stage {
    pub(super) fn slots(self) -> Vec<&'static [Button]> {
        match self {
            Self::Ready => vec![
                &[Button::Start],
                &[Button::Lock, Button::Unlock],
                &[Button::Cancel],
            ],
            Self::Recording => vec![
                &[Button::Pause, Button::Resume],
                &[Button::Finish],
                &[Button::Restart],
                &[Button::Discard],
            ],
            Self::Markup => MARKUP.to_vec(),
            Self::PictureMarkup => MARKUP
                .into_iter()
                .filter(|slot| *slot != [Button::Scroll])
                .collect(),
            Self::Scrolling => vec![&[Button::Copy], &[Button::Save], &[Button::Cancel]],
        }
    }

    pub(super) fn shows_text(self) -> bool {
        matches!(self, Self::Recording | Self::Scrolling)
    }

    fn marks(self) -> bool {
        matches!(self, Self::Markup | Self::PictureMarkup)
    }
}

impl Button {
    const ALL: [Self; 28] = [
        Self::Start,
        Self::Pause,
        Self::Resume,
        Self::Finish,
        Self::Restart,
        Self::Cancel,
        Self::Discard,
        Self::Lock,
        Self::Unlock,
        Self::Pen,
        Self::Highlighter,
        Self::Line,
        Self::Arrow,
        Self::Rectangle,
        Self::Ellipse,
        Self::Text,
        Self::Step,
        Self::Redact,
        Self::Blur,
        Self::Pixelate,
        Self::Colour,
        Self::Undo,
        Self::Redo,
        Self::Copy,
        Self::Save,
        Self::ReadText,
        Self::Pin,
        Self::Scroll,
    ];

    pub fn from_id(id: u16) -> Option<Self> {
        Self::ALL.into_iter().find(|button| button.id() == id)
    }

    pub fn for_tool(tool: Tool) -> Self {
        match tool {
            Tool::Pen => Self::Pen,
            Tool::Highlighter => Self::Highlighter,
            Tool::Line => Self::Line,
            Tool::Arrow => Self::Arrow,
            Tool::Rectangle => Self::Rectangle,
            Tool::Ellipse => Self::Ellipse,
            Tool::Text => Self::Text,
            Tool::Step => Self::Step,
            Tool::Redact => Self::Redact,
            Tool::Blur => Self::Blur,
            Tool::Pixelate => Self::Pixelate,
        }
    }

    pub fn tool(self) -> Option<Tool> {
        Tool::ALL
            .into_iter()
            .find(|tool| Self::for_tool(*tool) == self)
    }

    pub(super) fn id(self) -> u16 {
        self as u16
    }

    pub(super) fn face(self) -> Face {
        match self {
            Self::Start => Face::Labelled,
            Self::Finish => Face::Square,
            Self::Step => Face::Step,
            Self::Colour => Face::Swatch,
            Self::Pause => Face::Glyph(0xE769),
            Self::Resume => Face::Glyph(0xE768),
            Self::Restart => Face::Glyph(0xE72C),
            Self::Cancel => Face::Glyph(0xE711),
            Self::Discard => Face::Glyph(0xE74D),
            Self::Lock => Face::Glyph(0xE72E),
            Self::Unlock => Face::Glyph(0xE785),
            Self::Pen => Face::Glyph(0xED63),
            Self::Highlighter => Face::Glyph(0xED64),
            Self::Line => Face::Glyph(0xE738),
            Self::Arrow => Face::Glyph(0xE72A),
            Self::Rectangle => Face::Glyph(0xE739),
            Self::Ellipse => Face::Glyph(0xEA3A),
            Self::Text => Face::Glyph(0xE8D2),
            Self::Redact => Face::Glyph(0xE71A),
            Self::Blur => Face::Glyph(0xED1A),
            Self::Pixelate => Face::Glyph(0xF0E2),
            Self::Undo => Face::Glyph(0xE7A7),
            Self::Redo => Face::Glyph(0xE7A6),
            Self::Copy => Face::Glyph(0xE8C8),
            Self::Save => Face::Glyph(0xE74E),
            Self::ReadText => Face::Glyph(0xE8FE),
            Self::Pin => Face::Glyph(0xE718),
            Self::Scroll => Face::Glyph(0xEC8F),
        }
    }

    pub(super) fn text(self, texts: &MenuTexts) -> &str {
        match self {
            Self::Start => &texts.start_recording,
            Self::Pause => &texts.pause_recording,
            Self::Resume => &texts.resume_recording,
            Self::Finish => &texts.finish_recording,
            Self::Restart => &texts.restart_recording,
            Self::Cancel => &texts.cancel_recording,
            Self::Discard => &texts.discard_recording,
            Self::Lock => &texts.lock_area,
            Self::Unlock => &texts.unlock_area,
            Self::Pen => &texts.markup.pen,
            Self::Highlighter => &texts.markup.highlighter,
            Self::Line => &texts.markup.line,
            Self::Arrow => &texts.markup.arrow,
            Self::Rectangle => &texts.markup.rectangle,
            Self::Ellipse => &texts.markup.ellipse,
            Self::Text => &texts.markup.text,
            Self::Step => &texts.markup.step,
            Self::Redact => &texts.markup.redact,
            Self::Blur => &texts.markup.blur,
            Self::Pixelate => &texts.markup.pixelate,
            Self::Colour => &texts.markup.colour,
            Self::Undo => &texts.markup.undo,
            Self::Redo => &texts.markup.redo,
            Self::Copy => &texts.copy,
            Self::Save => &texts.save,
            Self::ReadText => &texts.read_text,
            Self::Pin => &texts.pin,
            Self::Scroll => &texts.scroll_capture,
        }
    }

    fn key(self, stage: Stage) -> Option<String> {
        if !stage.marks() {
            return None;
        }
        if let Some(tool) = self.tool() {
            return Some(tool.key().to_string());
        }
        let key = match self {
            Self::Undo => "Ctrl+Z",
            Self::Redo => "Ctrl+Y",
            Self::Copy => "Ctrl+C",
            Self::Save => "Ctrl+S",
            Self::ReadText => "O",
            Self::Pin => "F3",
            Self::Cancel => "Esc",
            _ => return None,
        };
        Some(key.to_owned())
    }

    pub(super) fn label(self, stage: Stage, texts: &MenuTexts) -> String {
        match self.key(stage) {
            Some(key) => format!("{} ({key})", self.text(texts)),
            None => self.text(texts).to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_button_is_found_by_its_id() {
        for button in Button::ALL {
            assert_eq!(Button::from_id(button.id()), Some(button));
        }
        assert_eq!(Button::from_id(0), None);
        assert_eq!(Button::from_id(29), None);
    }

    #[test]
    fn every_tool_has_a_button_on_the_markup_bar() {
        let markup: Vec<Button> = Stage::Markup
            .slots()
            .iter()
            .flat_map(|slot| slot.iter().copied())
            .collect();
        for tool in Tool::ALL {
            let button = Button::for_tool(tool);
            assert_eq!(button.tool(), Some(tool));
            assert!(markup.contains(&button), "{tool:?}");
        }
        assert_eq!(Button::Colour.tool(), None);
        assert!(markup.contains(&Button::Cancel));
        assert!(markup.contains(&Button::Pin));
        assert!(markup.contains(&Button::Scroll));
        assert!(Stage::Markup.slots().iter().all(|slot| slot.len() == 1));
    }

    #[test]
    fn markup_buttons_name_their_key_and_recording_buttons_do_not() {
        assert_eq!(Button::Arrow.key(Stage::Markup), Some("A".to_owned()));
        assert_eq!(Button::Undo.key(Stage::Markup), Some("Ctrl+Z".to_owned()));
        assert_eq!(Button::Cancel.key(Stage::Markup), Some("Esc".to_owned()));
        assert_eq!(Button::Pin.key(Stage::Markup), Some("F3".to_owned()));
        assert_eq!(Button::Colour.key(Stage::Markup), None);
        assert_eq!(Button::Cancel.key(Stage::Ready), None);
    }

    #[test]
    fn the_stages_offer_their_buttons() {
        assert_eq!(
            Stage::Ready.slots(),
            [
                [Button::Start].as_slice(),
                [Button::Lock, Button::Unlock].as_slice(),
                [Button::Cancel].as_slice(),
            ]
        );
        assert_eq!(
            Stage::Recording.slots(),
            [
                [Button::Pause, Button::Resume].as_slice(),
                [Button::Finish].as_slice(),
                [Button::Restart].as_slice(),
                [Button::Discard].as_slice(),
            ]
        );
        assert_eq!(
            Stage::Scrolling.slots(),
            [
                [Button::Copy].as_slice(),
                [Button::Save].as_slice(),
                [Button::Cancel].as_slice(),
            ]
        );
        let picture: Vec<Button> = Stage::PictureMarkup
            .slots()
            .iter()
            .flat_map(|slot| slot.iter().copied())
            .collect();
        assert!(!picture.contains(&Button::Scroll));
        assert_eq!(picture.len(), MARKUP.len() - 1);
        assert_eq!(
            Button::Arrow.key(Stage::PictureMarkup),
            Some("A".to_owned())
        );
        assert!(Stage::Scrolling.shows_text() && Stage::Recording.shows_text());
        assert!(!Stage::Markup.shows_text() && !Stage::Ready.shows_text());
        assert_eq!(Button::Copy.key(Stage::Scrolling), None);
    }

    #[test]
    fn a_slot_holds_one_button_or_a_pair_that_takes_turns() {
        for stage in [Stage::Ready, Stage::Recording] {
            assert!(
                stage
                    .slots()
                    .iter()
                    .all(|slot| (1..=2).contains(&slot.len()))
            );
            assert_eq!(
                stage.slots().iter().filter(|slot| slot.len() == 2).count(),
                1
            );
        }
    }

    #[test]
    fn only_start_shows_its_text_and_the_rest_show_icons() {
        for button in Button::ALL {
            let labelled = button.face() == Face::Labelled;
            assert_eq!(labelled, button == Button::Start, "{button:?}");
        }
        assert_eq!(Button::Finish.face(), Face::Square);
        assert_eq!(Button::Pause.face(), Face::Glyph(0xE769));
        assert_eq!(Button::Resume.face(), Face::Glyph(0xE768));
        assert_eq!(Button::Lock.face(), Face::Glyph(0xE72E));
        assert_eq!(Button::Unlock.face(), Face::Glyph(0xE785));
    }
}
