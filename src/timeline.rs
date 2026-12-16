use crate::project::Project;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TimelineState {
    Hold {
        frame_idx: usize,
        local_time: f32,
        duration: f32,
    },
    Transition {
        from_idx: usize,
        to_idx: usize,
        local_time: f32,
        duration: f32,
        progress: f32,
    },
    Empty,
}

#[derive(Debug, Clone)]
pub struct SegmentInfo {
    pub is_hold: bool,
    pub frame_idx: usize,
    pub next_frame_idx: Option<usize>,
    pub start_time: f32,
    pub end_time: f32,
    pub duration: f32,
}

pub struct Timeline {
    pub total_duration: f32,
    pub segments: Vec<SegmentInfo>,
}

impl Timeline {
    pub fn build(project: &Project) -> Self {
        let frames = &project.frames;
        if frames.is_empty() {
            return Self {
                total_duration: 0.0,
                segments: Vec::new(),
            };
        }

        let mut segments = Vec::new();
        let mut cur_time = 0.0f32;
        let count = frames.len();
        let loop_back = project.morph_settings.loop_back_to_first && count > 1;

        for (i, frame) in frames.iter().enumerate() {
            // Hold segment
            let hold_dur = frame.hold_duration.max(0.01);
            segments.push(SegmentInfo {
                is_hold: true,
                frame_idx: i,
                next_frame_idx: None,
                start_time: cur_time,
                end_time: cur_time + hold_dur,
                duration: hold_dur,
            });
            cur_time += hold_dur;

            // Transition segment
            let has_next = (i + 1 < count) || loop_back;
            if has_next {
                let next_idx = (i + 1) % count;
                let trans_dur = frame.transition_duration.max(0.01);
                segments.push(SegmentInfo {
                    is_hold: false,
                    frame_idx: i,
                    next_frame_idx: Some(next_idx),
                    start_time: cur_time,
                    end_time: cur_time + trans_dur,
                    duration: trans_dur,
                });
                cur_time += trans_dur;
            }
        }

        Self {
            total_duration: cur_time,
            segments,
        }
    }

    pub fn evaluate(&self, mut time: f32) -> TimelineState {
        if self.segments.is_empty() || self.total_duration <= 0.0 {
            return TimelineState::Empty;
        }

        // Wrap around if looping
        if time >= self.total_duration {
            time = time.rem_euclid(self.total_duration);
        } else if time < 0.0 {
            time = 0.0;
        }

        for seg in &self.segments {
            if time >= seg.start_time && time < seg.end_time {
                let local = time - seg.start_time;
                if seg.is_hold {
                    return TimelineState::Hold {
                        frame_idx: seg.frame_idx,
                        local_time: local,
                        duration: seg.duration,
                    };
                } else {
                    let progress = (local / seg.duration).clamp(0.0, 1.0);
                    return TimelineState::Transition {
                        from_idx: seg.frame_idx,
                        to_idx: seg.next_frame_idx.unwrap_or(0),
                        local_time: local,
                        duration: seg.duration,
                        progress,
                    };
                }
            }
        }

        // Fallback to last segment
        if let Some(last) = self.segments.last() {
            if last.is_hold {
                TimelineState::Hold {
                    frame_idx: last.frame_idx,
                    local_time: last.duration,
                    duration: last.duration,
                }
            } else {
                TimelineState::Transition {
                    from_idx: last.frame_idx,
                    to_idx: last.next_frame_idx.unwrap_or(0),
                    local_time: last.duration,
                    duration: last.duration,
                    progress: 1.0,
                }
            }
        } else {
            TimelineState::Empty
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Project;

    #[test]
    fn test_timeline_evaluation() {
        let mut proj = Project::default();
        proj.load_sample_comic_frames().unwrap();
        proj.morph_settings.loop_back_to_first = false;
        // 3 frames:
        // Frame 0: hold 1.5, trans 1.2
        // Frame 1: hold 1.5, trans 1.2
        // Frame 2: hold 1.5 (no trans because loop_back = false)
        // Total = 1.5 + 1.2 + 1.5 + 1.2 + 1.5 = 6.9s

        let tl = Timeline::build(&proj);
        assert!((tl.total_duration - 6.9).abs() < 1e-4);

        // At t = 0.5 -> Hold frame 0
        match tl.evaluate(0.5) {
            TimelineState::Hold { frame_idx, .. } => assert_eq!(frame_idx, 0),
            _ => panic!("Expected hold"),
        }

        // At t = 2.0 -> Transition frame 0 -> 1 (since 1.5 <= t < 2.7)
        match tl.evaluate(2.0) {
            TimelineState::Transition { from_idx, to_idx, progress, .. } => {
                assert_eq!(from_idx, 0);
                assert_eq!(to_idx, 1);
                assert!((progress - (0.5 / 1.2)).abs() < 1e-3);
            }
            _ => panic!("Expected transition"),
        }
    }
}
