//! What the face of the held person looks like. Only in memory, and only while autofocus is on.

/// A face as 128 numbers of length 1 together. Two of the same person point the same way.
pub type Print = [f32; 128];

/// One look at a face.
#[derive(Debug, Clone, Copy)]
pub struct Portrait {
    pub print: Print,
    /// Sharp and whole, from whatever side: when it is unlike, that is not for the picture.
    pub sharp: bool,
    /// Sharp, from the front and whole. Only such a look shows what somebody looks like, and only
    /// such a look can say that it is somebody else: a blurred face resembles nobody.
    pub good: bool,
    /// As sharp and whole, but turned farther: enough to begin with, as long as nothing better is
    /// known. A blurred look is not, because blurred faces resemble each other.
    pub turned: bool,
}

/// So many looks are kept.
const MOST: usize = 20;

#[derive(Debug, Clone, Default)]
pub struct Memory {
    prints: Vec<Print>,
}

impl Memory {
    pub fn is_empty(&self) -> bool {
        self.prints.is_empty()
    }

    pub fn len(&self) -> usize {
        self.prints.len()
    }

    pub fn forget(&mut self) {
        self.prints.clear();
    }

    pub fn add(&mut self, print: &Print) {
        if self.prints.len() == MOST {
            self.prints.remove(0);
        }
        self.prints.push(*print);
    }

    /// How much this face resembles the kept ones, `-1..1`.
    pub fn likeness(&self, print: &Print) -> f64 {
        let mut mean = [0.0_f64; 128];
        for kept in &self.prints {
            for (sum, value) in mean.iter_mut().zip(kept) {
                *sum += f64::from(*value);
            }
        }
        let length = mean.iter().map(|m| m * m).sum::<f64>().sqrt();
        let both: f64 = mean.iter().zip(print).map(|(m, p)| m * f64::from(*p)).sum();
        both / length.max(1e-9)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn print(at: usize) -> Print {
        std::array::from_fn(|i| if i == at { 1.0 } else { 0.0 })
    }

    #[test]
    fn it_resembles_the_mean_of_what_was_kept() {
        let mut memory = Memory::default();
        assert!(memory.is_empty());
        memory.add(&print(0));
        assert!((memory.likeness(&print(0)) - 1.0).abs() < 1e-6);
        assert!(memory.likeness(&print(1)).abs() < 1e-6);
        memory.add(&print(1));
        assert!((memory.likeness(&print(0)) - 0.5_f64.sqrt()).abs() < 1e-6);
        memory.forget();
        assert_eq!((memory.len(), memory.likeness(&print(0))), (0, 0.0));
    }

    #[test]
    fn the_oldest_look_goes_first() {
        let mut memory = Memory::default();
        memory.add(&print(0));
        for _ in 0..MOST {
            memory.add(&print(1));
        }
        assert_eq!(memory.len(), MOST);
        assert!(memory.likeness(&print(0)).abs() < 1e-6);
    }
}
