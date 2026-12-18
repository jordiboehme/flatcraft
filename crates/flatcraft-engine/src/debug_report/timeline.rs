//! The status timeline of a debug report: the plotter's replies to the
//! status question (`ESC 0x05`), read from the session's byte log, grouped
//! by job and run-length coded. No status history is kept anywhere else.

use flatcraft_device::bytelog::Dir;
use serde::Serialize;

use crate::debug_export::jobs_in;
use crate::jobs::log::LogRow;
use crate::jobs::state::JobId;

/// How many jobs the timeline keeps (the newest).
pub const TIMELINE_JOBS: usize = 5;

/// How many runs a job keeps at each end. A status that flips for hours
/// would make a long list; the runs in the middle are counted instead.
pub const RUNS_KEPT: usize = 20;

/// The name of the group of byte rows that belong to no job.
const OUTSIDE: &str = "outside a job";

/// The bytes of the status question.
const STATUS_QUESTION: &[u8] = b"\x1b\x05";

/// A stretch of equal status replies.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StatusRun {
    pub status: String,
    /// Seconds into the log of the first reply of the run.
    pub from_s: f64,
    /// Seconds into the log of the last reply of the run.
    pub to_s: f64,
    /// How many replies the run holds.
    pub count: u32,
}

/// The status runs of one job.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct JobTimeline {
    pub job: String,
    /// The first and the last [`RUNS_KEPT`] runs.
    pub runs: Vec<StatusRun>,
    /// How many runs in the middle were left out.
    #[serde(skip_serializing_if = "is_zero")]
    pub left_out: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// One job's state while walking the rows.
struct Group {
    id: Option<JobId>,
    /// The status question was sent and its reply is still to come.
    armed: bool,
    runs: Vec<StatusRun>,
}

/// The reply text as a status: the end mark and whitespace stripped.
fn status_of(bytes: &[u8]) -> String {
    let text: String = String::from_utf8_lossy(bytes)
        .chars()
        .filter(|&c| c != '\u{3}' && !c.is_whitespace())
        .collect();
    if text.is_empty() {
        "(empty)".to_string()
    } else {
        text
    }
}

/// The status replies of the newest [`TIMELINE_JOBS`] jobs that asked the
/// plotter for its status, oldest first. A job that never asked (an HPGL
/// job) has no group.
pub fn status_timeline(rows: &[LogRow]) -> Vec<JobTimeline> {
    let mut groups: Vec<Group> = Vec::new();
    for row in rows {
        let LogRow::Bytes { job, entry, .. } = row else {
            continue;
        };
        let at = match groups.iter().position(|g| g.id == *job) {
            Some(at) => at,
            None => {
                groups.push(Group {
                    id: *job,
                    armed: false,
                    runs: Vec::new(),
                });
                groups.len() - 1
            }
        };
        let group = &mut groups[at];
        match entry.dir {
            Dir::Out => group.armed = entry.bytes == STATUS_QUESTION,
            Dir::In if group.armed => {
                group.armed = false;
                let status = status_of(&entry.bytes);
                let t = entry.t_ms as f64 / 1000.0;
                match group.runs.last_mut() {
                    Some(run) if run.status == status => {
                        run.to_s = t;
                        run.count += 1;
                    }
                    _ => group.runs.push(StatusRun {
                        status,
                        from_s: t,
                        to_s: t,
                        count: 1,
                    }),
                }
            }
            Dir::In => {}
        }
    }
    let names = jobs_in(rows);
    let mut out: Vec<JobTimeline> = groups
        .into_iter()
        .filter(|g| !g.runs.is_empty())
        .map(|g| {
            let job = match g.id {
                None => OUTSIDE.to_string(),
                Some(id) => {
                    let name = names
                        .iter()
                        .find(|(j, _)| *j == id)
                        .map(|(_, n)| n.as_str())
                        .unwrap_or_default();
                    let plain = format!("Job #{}", id.0);
                    if name.is_empty() || name == plain {
                        plain
                    } else {
                        format!("{plain} {name}")
                    }
                }
            };
            let mut runs = g.runs;
            let left_out = runs.len().saturating_sub(2 * RUNS_KEPT);
            if left_out > 0 {
                runs.drain(RUNS_KEPT..RUNS_KEPT + left_out);
            }
            JobTimeline {
                job,
                runs,
                left_out,
            }
        })
        .collect();
    let skip = out.len().saturating_sub(TIMELINE_JOBS);
    out.drain(..skip);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::log::{JobMarker, MarkerEdge};
    use flatcraft_device::bytelog::LogEntry;

    fn row(job: Option<u64>, t_ms: u64, dir: Dir, bytes: &[u8]) -> LogRow {
        LogRow::Bytes {
            job: job.map(JobId),
            ep: 0x01,
            entry: LogEntry {
                t_ms,
                dir,
                bytes: bytes.to_vec(),
            },
        }
    }

    fn ask(job: Option<u64>, t_ms: u64) -> LogRow {
        row(job, t_ms, Dir::Out, b"\x1b\x05")
    }

    fn reply(job: Option<u64>, t_ms: u64, text: &str) -> LogRow {
        row(job, t_ms, Dir::In, text.as_bytes())
    }

    fn run(status: &str, from_s: f64, to_s: f64, count: u32) -> StatusRun {
        StatusRun {
            status: status.into(),
            from_s,
            to_s,
            count,
        }
    }

    #[test]
    fn replies_to_status_questions_become_runs() {
        let rows = vec![
            ask(Some(1), 1000),
            reply(Some(1), 1010, "1\x03"),
            ask(Some(1), 3000),
            reply(Some(1), 3010, "1\x03"),
            ask(Some(1), 5000),
            reply(Some(1), 5010, "0\x03"),
        ];
        let t = status_timeline(&rows);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].job, "Job #1");
        assert_eq!(
            t[0].runs,
            vec![run("1", 1.01, 3.01, 2), run("0", 5.01, 5.01, 1)]
        );
    }

    #[test]
    fn a_reply_without_a_question_is_not_a_status() {
        let rows = vec![
            row(Some(1), 10, Dir::Out, b"H\x03"),
            reply(Some(1), 20, "0\x03"),
        ];
        assert!(status_timeline(&rows).is_empty());
    }

    #[test]
    fn a_question_is_answered_once_and_other_output_disarms_it() {
        let rows = vec![
            ask(Some(1), 10),
            reply(Some(1), 20, "1\x03"),
            reply(Some(1), 30, "0\x03"),
            ask(Some(1), 40),
            row(Some(1), 50, Dir::Out, b"M0,0\x03"),
            reply(Some(1), 60, "3\x03"),
            ask(Some(1), 70),
            reply(Some(1), 80, "\x03"),
        ];
        let t = status_timeline(&rows);
        assert_eq!(
            t[0].runs,
            vec![run("1", 0.02, 0.02, 1), run("(empty)", 0.08, 0.08, 1)]
        );
    }

    #[test]
    fn a_paused_then_cancelled_job_shows_3_then_4_then_0() {
        let mut rows = Vec::new();
        for (i, s) in ["1", "3", "3", "4", "0"].iter().enumerate() {
            let t = i as u64 * 1000;
            rows.push(ask(Some(1), t));
            rows.push(reply(Some(1), t + 5, &format!("{s}\x03")));
        }
        let t = status_timeline(&rows);
        let statuses: Vec<(&str, u32)> = t[0]
            .runs
            .iter()
            .map(|r| (r.status.as_str(), r.count))
            .collect();
        assert_eq!(statuses, vec![("1", 1), ("3", 2), ("4", 1), ("0", 1)]);
    }

    fn start(job: u64, name: &str) -> LogRow {
        LogRow::Marker(JobMarker {
            edge: MarkerEdge::Start,
            at: "2026-12-18T10:00:00Z".into(),
            job: JobId(job),
            name: name.into(),
            step: None,
            machine: "Cameo 2".into(),
            machine_id: crate::machines::MachineId("m".into()),
            plotter: "Silhouette Cameo 2".into(),
            serial: None,
        })
    }

    #[test]
    fn only_the_newest_jobs_are_kept() {
        let mut rows = Vec::new();
        for n in 1..=7u64 {
            rows.push(start(n, &format!("cut {n}")));
            rows.push(ask(Some(n), n * 1000));
            rows.push(reply(Some(n), n * 1000 + 5, "0\x03"));
        }
        let t = status_timeline(&rows);
        assert_eq!(t.len(), TIMELINE_JOBS);
        assert_eq!(t[0].job, "Job #3 cut 3");
        assert_eq!(t[TIMELINE_JOBS - 1].job, "Job #7 cut 7");
    }

    #[test]
    fn two_jobs_at_once_keep_their_own_runs() {
        let rows = vec![
            ask(Some(1), 10),
            ask(Some(2), 20),
            reply(Some(2), 30, "1"),
            reply(Some(1), 40, "3"),
        ];
        let t = status_timeline(&rows);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].runs, vec![run("3", 0.04, 0.04, 1)]);
        assert_eq!(t[1].runs, vec![run("1", 0.03, 0.03, 1)]);
    }

    #[test]
    fn a_long_flip_keeps_the_first_and_last_runs_and_counts_the_rest() {
        let mut rows = Vec::new();
        let n = 2 * RUNS_KEPT + 7;
        for i in 0..n as u64 {
            rows.push(ask(Some(1), i * 1000));
            let s = if i % 2 == 0 { "1" } else { "3" };
            rows.push(reply(Some(1), i * 1000 + 5, &format!("{s}\x03")));
        }
        let t = status_timeline(&rows);
        assert_eq!(t[0].runs.len(), 2 * RUNS_KEPT);
        assert_eq!(t[0].left_out, 7);
        assert_eq!(t[0].runs[0].from_s, 0.005);
        assert_eq!(
            t[0].runs[2 * RUNS_KEPT - 1].from_s,
            (n as u64 - 1) as f64 + 0.005
        );
        let json = serde_json::to_value(&t[0]).unwrap();
        assert_eq!(json["left_out"], 7);
        let short = status_timeline(&[ask(Some(2), 1), reply(Some(2), 2, "0")]);
        assert_eq!(short[0].left_out, 0);
        assert!(
            serde_json::to_value(&short[0])
                .unwrap()
                .get("left_out")
                .is_none()
        );
    }

    #[test]
    fn rows_outside_a_job_get_their_own_group() {
        let rows = vec![ask(None, 10), reply(None, 20, "0\x03")];
        let t = status_timeline(&rows);
        assert_eq!(t[0].job, "outside a job");
    }
}
