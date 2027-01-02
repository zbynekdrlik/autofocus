//! The two panels beside the camera picture on the cameraman's monitor. Drawn here, vcapture only
//! copies the pixels to the screen (zbynekdrlik/vstack#119).

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use af_api::config::Lens;
use af_api::{Activity, Report};

pub const WIDTH: usize = 240;
pub const HEIGHT: usize = 810;
/// Left and right.
pub const COUNT: usize = 2;

static FONT: &[u8] = include_bytes!("../font/DejaVuSans-Bold.ttf");

type Colour = [u8; 3];
const WHITE: Colour = [235, 235, 235];
const GREY: Colour = [140, 140, 140];
const DARK: Colour = [45, 45, 45];
const BLACK: Colour = [0, 0, 0];
const GREEN: Colour = [40, 200, 90];
const YELLOW: Colour = [245, 195, 40];
const RED: Colour = [235, 70, 60];

/// From here on the picture is sharp, and below the second one it is lost, in percent. The same
/// limits as in af-core's guide.
const SHARP: u8 = 75;
const LOST: u8 = 45;
/// The sharpness is shown in so many steps.
const STEPS: f64 = 20.0;
/// The scale of the lens shows at least this much of its travel, in thousandths.
const SCALE: u16 = 60;

/// Everything that is shown, rounded: while it is the same, the pixels are the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct View {
    pub activity: Activity,
    pub faces: usize,
    /// Counted from 1.
    pub locked: Option<usize>,
    /// The person is turned away.
    pub turned: bool,
    /// In percent, in steps of 5: the last digit would only flicker.
    pub sharpness: Option<u8>,
    /// Lens position in thousandths, and the ends of its scale.
    pub focus: Option<(u16, u16, u16)>,
    pub millimetres: Option<u16>,
    /// The one that autofocus counts with.
    pub lens: Lens,
    /// The HFR button switches autofocus, and only twice at once it goes on to the next person.
    pub hfr_switches: bool,
}

impl View {
    /// `faces`: how many there are, and the index of the one that is measured.
    pub fn new(
        activity: Activity,
        faces: (usize, Option<usize>),
        report: &Report,
        millimetres: Option<f64>,
        travel: &mut Travel,
    ) -> Self {
        let on = activity != Activity::Off;
        let position = report
            .focus
            .filter(|_| on)
            .map(|f| (f * 1000.0).round() as u16);
        Self {
            activity,
            faces: faces.0,
            locked: faces.1.map(|i| i + 1),
            turned: report.turned && activity != Activity::Off,
            sharpness: report
                .quality
                .map(|q| (q.clamp(0.0, 1.0) * STEPS).round() as u8 * (100.0 / STEPS) as u8),
            focus: travel.show(position),
            millimetres: millimetres.map(|mm| mm.round() as u16),
            lens: Lens::default(),
            hfr_switches: false,
        }
    }
}

/// The part of the lens travel that was used since autofocus was switched on. The whole travel
/// would be useless as a scale: a person walks in a tenth of it.
#[derive(Debug, Default)]
pub struct Travel(Option<(u16, u16)>);

impl Travel {
    fn show(&mut self, position: Option<u16>) -> Option<(u16, u16, u16)> {
        let Some(at) = position else {
            self.0 = None;
            return None;
        };
        let half = SCALE / 2;
        let (from, to) = self
            .0
            .unwrap_or((at.saturating_sub(half), at.saturating_add(half)));
        let ends = (from.min(at), to.max(at));
        self.0 = Some(ends);
        Some((at, ends.0, ends.1))
    }
}

/// Draw both panels: BGRA, the left one first, rows from the top.
pub fn draw(view: &View) -> Vec<u8> {
    let mut left = Panel::new();
    left.state(view);
    let mut right = Panel::new();
    right.measures(view);
    let mut pixels = left.pixels;
    pixels.append(&mut right.pixels);
    pixels
}

struct Panel {
    pixels: Vec<u8>,
    font: FontRef<'static>,
}

impl Panel {
    fn new() -> Self {
        Self {
            pixels: [0, 0, 0, 255].repeat(WIDTH * HEIGHT),
            font: FontRef::try_from_slice(FONT).expect("the embedded font is a font"),
        }
    }

    /// Whether it is on, what it does, and which face it follows.
    fn state(&mut self, view: &View) {
        let on = view.activity != Activity::Off;
        self.label(40, "AUTOFOCUS");
        let (word, colour) = if on {
            ("ZAPNUTÝ", GREEN)
        } else {
            ("VYPNUTÝ", GREY)
        };
        self.rect(12, 80, WIDTH - 24, 84, colour);
        self.text(122, 40.0, word, BLACK);
        self.buttons(view.hfr_switches);
        if !on && view.faces == 0 {
            return;
        }

        self.label(205, "OBRAZ");
        let lines: (&[&str], Colour) = match (view.activity, view.sharpness) {
            // The lens goes with the body until the face is back.
            (Activity::Holding | Activity::Searching, _) if view.turned => {
                (&["DRŽÍM", "CHRBÁT"], WHITE)
            }
            (Activity::NoFace, _) => (&["BEZ", "TVÁRE"], RED),
            (Activity::Searching, _) => (&["HĽADÁM"], YELLOW),
            (Activity::Holding, Some(s)) if s < SHARP => (&["NEOSTRÝ"], sharpness_colour(s)),
            (Activity::Holding, Some(_)) => (&["OSTRÝ"], GREEN),
            // Nobody knows how sharp this could be.
            (Activity::Holding, None) => (&["DRŽÍM"], WHITE),
            (Activity::Off, Some(SHARP..)) => (&["OSTRÝ"], GREEN),
            (Activity::Off, Some(s)) => (&["NEOSTRÝ"], sharpness_colour(s)),
            // Only passing the sharpest point shows how sharp this face can be.
            (Activity::Off, None) => (&["PRETOČ CEZ", "OSTRÉ"], GREY),
            (Activity::Waiting, _) => (&["ČAKÁM NA", "KAMERU"], RED),
        };
        for (i, line) in lines.0.iter().enumerate() {
            self.text(262 + 58 * i, 54.0, line, lines.1);
        }

        self.label(410, "TVÁR");
        let faces = view.faces;
        let (text, colour) = match view.locked {
            Some(locked) => (format!("{locked} / {faces}"), WHITE),
            None => (format!("– / {faces}"), GREY),
        };
        self.text(480, 72.0, &text, colour);
    }

    /// How to switch it on, go on to another person and switch it off. Always at the same place, also
    /// while it is off (owner, 30.12.2026).
    fn buttons(&mut self, hfr_switches: bool) {
        let (on, next, off) = if hfr_switches {
            ("HFR zapnúť", "HFR 2x rýchlo", "HFR vypnúť")
        } else {
            ("tlačidlo 1", "HFR", "tlačidlo 1")
        };
        self.rect(12, 560, WIDTH - 24, 2, DARK);
        for (i, (what, button)) in [("ZAPNÚŤ", on), ("ĎALŠIA OSOBA", next), ("VYPNÚŤ", off)]
            .into_iter()
            .enumerate()
        {
            let y = 605 + 70 * i;
            self.text(y, 20.0, what, GREY);
            self.text(y + 28, 28.0, button, WHITE);
        }
    }

    /// Sharpness, lens position and focal length.
    fn measures(&mut self, view: &View) {
        self.label(40, "OSTROSŤ");
        let (bar_y, bar) = (150, 330);
        self.rect(70, bar_y, 100, bar, DARK);
        let height = |percent: u8| bar * usize::from(percent) / 100;
        match view.sharpness {
            Some(s) => {
                self.text(100, 58.0, &format!("{s} %"), sharpness_colour(s));
                self.rect(
                    70,
                    bar_y + bar - height(s),
                    100,
                    height(s),
                    sharpness_colour(s),
                );
            }
            None => self.text(100, 58.0, "–", GREY),
        }
        // Above this line it is sharp.
        self.rect(50, bar_y + bar - height(SHARP) - 2, 140, 4, WHITE);

        self.label(545, "OBJEKTÍV");
        let (from, width) = (20, WIDTH - 40);
        self.rect(from, 600, width, 8, DARK);
        if let Some((at, low, high)) = view.focus {
            let share = usize::from(at - low) * width / usize::from(high - low).max(1);
            let x = (from + share).clamp(from + 7, from + width - 7);
            self.rect(x - 7, 580, 14, 48, WHITE);
        }
        self.text_at(from, 655, 20.0, "blízko", GREY);
        let far = "ďaleko";
        self.text_at(WIDTH - from - self.width(20.0, far), 655, 20.0, far, GREY);

        self.label(715, "ZOOM");
        match view.millimetres {
            Some(mm) => self.text(762, 44.0, &format!("{mm} mm"), WHITE),
            None => self.text(762, 44.0, "–", GREY),
        }
        self.text(795, 18.0, view.lens.millimetres(), GREY);
    }

    fn label(&mut self, y: usize, text: &str) {
        self.text(y, 26.0, text, GREY);
    }

    fn rect(&mut self, x: usize, y: usize, width: usize, height: usize, colour: Colour) {
        for y in y..(y + height).min(HEIGHT) {
            for x in x..(x + width).min(WIDTH) {
                self.blend(x, y, colour, 1.0);
            }
        }
    }

    /// In the middle of the panel, its capital letters around `y`. Made smaller when it does not
    /// fit.
    fn text(&mut self, y: usize, size: f32, text: &str, colour: Colour) {
        let room = WIDTH - 20;
        let size = size * (room as f32 / self.width(size, text) as f32).min(1.0);
        let x = WIDTH.saturating_sub(self.width(size, text)) / 2;
        self.text_at(x, y, size, text, colour);
    }

    fn width(&self, size: f32, text: &str) -> usize {
        let font = self.font.as_scaled(PxScale::from(size));
        let width: f32 = text.chars().map(|c| font.h_advance(font.glyph_id(c))).sum();
        width.ceil() as usize
    }

    fn text_at(&mut self, x: usize, y: usize, size: f32, text: &str, colour: Colour) {
        let scale = PxScale::from(size);
        let font = self.font.clone();
        let scaled = font.as_scaled(scale);
        // Capital letters are about 0.63 of the size high.
        let (mut x, base) = (x as f32, y as f32 + 0.31 * size);
        for c in text.chars() {
            let glyph = font
                .glyph_id(c)
                .with_scale_and_position(scale, point(x, base));
            x += scaled.h_advance(glyph.id);
            let Some(outline) = font.outline_glyph(glyph) else {
                continue;
            };
            let corner = outline.px_bounds().min;
            outline.draw(|dx, dy, cover| {
                let (x, y) = (corner.x + dx as f32, corner.y + dy as f32);
                if x >= 0.0 && y >= 0.0 && (x as usize) < WIDTH && (y as usize) < HEIGHT {
                    self.blend(x as usize, y as usize, colour, cover.min(1.0));
                }
            });
        }
    }

    fn blend(&mut self, x: usize, y: usize, colour: Colour, cover: f32) {
        let at = (y * WIDTH + x) * 4;
        for (old, new) in self.pixels[at..at + 3].iter_mut().zip(colour.iter().rev()) {
            *old = (f32::from(*old) * (1.0 - cover) + f32::from(*new) * cover).round() as u8;
        }
    }
}

fn sharpness_colour(percent: u8) -> Colour {
    match percent {
        SHARP.. => GREEN,
        LOST.. => YELLOW,
        _ => RED,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: View = View {
        activity: Activity::Holding,
        faces: 3,
        locked: Some(2),
        turned: false,
        sharpness: Some(92),
        focus: Some((893, 863, 923)),
        millimetres: Some(171),
        lens: Lens::Lumix100To300,
        hfr_switches: false,
    };

    #[test]
    fn it_says_how_hfr_goes_on_to_the_next_person() {
        let twice = View {
            hfr_switches: true,
            ..VIEW
        };
        assert_ne!(draw(&VIEW), draw(&twice));
    }

    fn pixel(pixels: &[u8], panel: usize, x: usize, y: usize) -> [u8; 4] {
        let at = ((panel * HEIGHT + y) * WIDTH + x) * 4;
        pixels[at..at + 4].try_into().unwrap()
    }

    fn bgra([r, g, b]: Colour) -> [u8; 4] {
        [b, g, r, 255]
    }

    #[test]
    fn the_pixels_are_two_opaque_panels() {
        let pixels = draw(&VIEW);
        assert_eq!(pixels.len(), 1_555_200);
        assert!(pixels.chunks(4).all(|p| p[3] == 255));
    }

    /// The rows of the left panel from here on tell the buttons.
    fn buttons(view: &View) -> Vec<u8> {
        draw(view)[590 * WIDTH * 4..HEIGHT * WIDTH * 4].to_vec()
    }

    #[test]
    fn it_tells_the_buttons_in_every_state() {
        for hfr_switches in [false, true] {
            let on = View {
                hfr_switches,
                ..VIEW
            };
            let told = buttons(&on);
            assert!(told.chunks(4).any(|p| p == bgra(WHITE)), "{hfr_switches}");
            for (activity, faces) in [
                (Activity::Off, 0),
                (Activity::Off, 1),
                (Activity::NoFace, 0),
                (Activity::Waiting, 0),
                (Activity::Holding, 1),
            ] {
                let view = View {
                    activity,
                    faces,
                    ..on
                };
                assert!(buttons(&view) == told, "{hfr_switches} {activity:?}");
            }
        }
        let twice = View {
            hfr_switches: true,
            ..VIEW
        };
        assert!(buttons(&VIEW) != buttons(&twice));
    }

    #[test]
    fn it_says_which_lens_it_counts_with() {
        let wide = View {
            lens: Lens::Canon16To35,
            ..VIEW
        };
        let right = |view| draw(view)[HEIGHT * WIDTH * 4..].to_vec();
        assert!(right(&VIEW) != right(&wide));
    }

    #[test]
    fn on_is_green_and_off_without_a_face_is_grey_with_nothing_below() {
        let on = draw(&VIEW);
        assert_eq!(pixel(&on, 0, 15, 85), bgra(GREEN));
        let off = draw(&View {
            activity: Activity::Off,
            faces: 0,
            ..VIEW
        });
        assert_eq!(pixel(&off, 0, 15, 85), bgra(GREY));
        assert!(
            off[200 * WIDTH * 4..555 * WIDTH * 4]
                .chunks(4)
                .all(|p| p == [0, 0, 0, 255])
        );
    }

    #[test]
    fn the_bar_is_as_high_and_coloured_as_the_picture_is_sharp() {
        for (sharpness, colour) in [
            (92, GREEN),
            (75, GREEN),
            (74, YELLOW),
            (45, YELLOW),
            (20, RED),
        ] {
            let pixels = draw(&View {
                sharpness: Some(sharpness),
                ..VIEW
            });
            let filled = (150..480)
                .filter(|&y| pixel(&pixels, 1, 75, y) == bgra(colour))
                .count();
            let wanted = 330 * usize::from(sharpness) / 100;
            assert!(filled.abs_diff(wanted) <= 4, "{sharpness}: {filled}");
        }
    }

    #[test]
    fn every_state_looks_different_and_every_letter_exists() {
        let mut seen = Vec::new();
        for (activity, sharpness) in [
            (Activity::Off, None),
            (Activity::Off, Some(60)),
            (Activity::Off, Some(90)),
            (Activity::Waiting, None),
            (Activity::NoFace, None),
            (Activity::Searching, Some(60)),
            (Activity::Holding, Some(60)),
            (Activity::Holding, None),
            (Activity::Holding, Some(90)),
        ] {
            let pixels = draw(&View {
                activity,
                sharpness,
                ..VIEW
            });
            let left = pixels[..HEIGHT * WIDTH * 4].to_vec();
            assert!(!seen.contains(&left), "{activity:?}");
            seen.push(left);
        }
        let font = FontRef::try_from_slice(FONT).unwrap();
        for c in "AUTOFOCUSZPNÝVBRTÁEHĽDOČKMŤJÍLŽÚĎŠ–/%ďalekoblízkoHFRzapnúťvypnúťrýchlotlačidlox0123456789".chars() {
            assert_ne!(font.glyph_id(c).0, 0, "{c}");
        }
    }

    #[test]
    fn the_scale_of_the_lens_grows_with_its_way_and_starts_over_when_off() {
        let mut travel = Travel::default();
        assert_eq!(travel.show(Some(900)), Some((900, 870, 930)));
        assert_eq!(travel.show(Some(950)), Some((950, 870, 950)));
        assert_eq!(travel.show(Some(900)), Some((900, 870, 950)));
        assert_eq!(travel.show(None), None);
        assert_eq!(travel.show(Some(10)), Some((10, 0, 40)));
    }
}
