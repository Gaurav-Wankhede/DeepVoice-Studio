/// Capture raw input without routing playback back through the microphone.
#[derive(Default)]
pub(super) struct Audition {
    samples: Vec<f32>,
}
impl Audition {
    pub fn prepare(&mut self, frame: usize) {
        self.samples = Vec::with_capacity(frame.saturating_mul(1500));
    }
    pub fn clear(&mut self) {
        self.samples.clear();
    }
    pub fn apply(&mut self, input: &[f32]) {
        self.samples.extend_from_slice(input);
    }
    pub fn finish(&mut self, rate: u32) -> Result<(Vec<f32>, u32), String> {
        if self.samples.len() < rate as usize / 4 {
            return Err("Speak for at least a moment before pressing Listen.".into());
        }
        Ok((std::mem::take(&mut self.samples), rate))
    }
    pub fn status(&self, rate: u32) -> (bool, f32) {
        (false, self.samples.len() as f32 / rate.max(1) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capture_continues_until_listen_and_does_not_modify_input() {
        let mut test = Audition::default();
        test.prepare(2);
        assert!(test.finish(200).is_err());
        for _ in 0..1600 {
            test.apply(&[1., 2.]);
        }
        assert_eq!(test.status(200), (false, 16.));
        let (samples, rate) = test.finish(200).unwrap();
        assert_eq!(rate, 200);
        assert_eq!(samples.len(), 3200);
        assert_eq!(test.status(rate), (false, 0.));
    }
}
