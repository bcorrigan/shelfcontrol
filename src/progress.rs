use std::time::{Duration, Instant};

use time::format_description::BorrowedFormatItem;
use time::macros::format_description;
use time::OffsetDateTime;

pub const DEFAULT_LOG_EVERY: usize = 1000;

const ETA_FORMAT: &[BorrowedFormatItem<'_>] = format_description!("[hour]:[minute]:[second]");

/// Summary timing metrics for a completed pipeline stage (`scan`, `embed`, `tag`, `graph`).
#[derive(Debug, Clone)]
pub struct StageSummary {
	pub stage: &'static str,
	pub items: usize,
	pub wall_elapsed: Duration,
	pub work_elapsed: Duration,
}

impl StageSummary {
	pub fn rate_per_sec(&self) -> f64 {
		let secs = self.wall_elapsed.as_secs_f64();
		if secs > 0.0 {
			self.items as f64 / secs
		} else {
			0.0
		}
	}

	pub fn avg_wall_ms(&self) -> f64 {
		if self.items > 0 {
			(self.wall_elapsed.as_secs_f64() * 1000.0) / self.items as f64
		} else {
			0.0
		}
	}

	pub fn avg_work_ms(&self) -> f64 {
		if self.items > 0 {
			(self.work_elapsed.as_secs_f64() * 1000.0) / self.items as f64
		} else {
			0.0
		}
	}
}

/// Consistent periodic progress reporter (default every 1,000 books) with
/// batch/overall throughput, average ms/book (wall + active work), remaining time, and wall-clock ETA.
pub struct ProgressReporter {
	stage: &'static str,
	work_label: &'static str,
	total: usize,
	log_every: usize,
	start: Instant,
	last_log_time: Instant,
	last_log_done: usize,
	last_log_work: Duration,
	total_work: Duration,
	next_log_at: usize,
}

impl ProgressReporter {
	pub fn new(stage: &'static str, work_label: &'static str, total: usize, log_every: usize) -> Self {
		let now = Instant::now();
		let step = log_every.max(1);
		Self {
			stage,
			work_label,
			total,
			log_every: step,
			start: now,
			last_log_time: now,
			last_log_done: 0,
			last_log_work: Duration::ZERO,
			total_work: Duration::ZERO,
			next_log_at: step,
		}
	}

	/// Record progress up to `done` items and `work_delta` active stage compute time.
	/// Prints a formatted progress line whenever `done` crosses the `log_every` boundary or reaches `total`.
	pub fn record(&mut self, done: usize, work_delta: Duration, extra: Option<&str>) {
		self.total_work += work_delta;
		if done == 0 {
			return;
		}
		if done >= self.next_log_at || (self.total > 0 && done >= self.total) {
			self.print_line(done, extra);
			while self.next_log_at <= done {
				self.next_log_at = self.next_log_at.saturating_add(self.log_every);
			}
			self.last_log_time = Instant::now();
			self.last_log_done = done;
			self.last_log_work = self.total_work;
		}
	}

	fn print_line(&self, done: usize, extra: Option<&str>) {
		let now = Instant::now();
		let overall_secs = now.duration_since(self.start).as_secs_f64().max(1e-6);
		let batch_secs = now.duration_since(self.last_log_time).as_secs_f64().max(1e-6);
		let batch_items = done.saturating_sub(self.last_log_done).max(1);

		let overall_rate = done as f64 / overall_secs;
		let batch_rate = batch_items as f64 / batch_secs;

		let avg_wall_ms = (overall_secs * 1000.0) / done as f64;
		let avg_work_ms = (self.total_work.as_secs_f64() * 1000.0) / done as f64;
		let batch_work_ms =
			(self.total_work.saturating_sub(self.last_log_work).as_secs_f64() * 1000.0) / batch_items as f64;

		let pct = if self.total > 0 {
			((done as f64 / self.total as f64) * 100.0).min(100.0)
		} else {
			100.0
		};

		let remaining_items = self.total.saturating_sub(done);
		let rem_secs = if overall_rate > 0.0 {
			remaining_items as f64 / overall_rate
		} else {
			0.0
		};

		let eta_str = format_eta_utc(rem_secs);
		let rem_str = format_duration(rem_secs);

		let suffix = match extra {
			Some(note) if !note.is_empty() => format!(" | {}", note),
			_ => String::new(),
		};

		println!(
			"[{}] {}/{} ({:.1}%) | batch {:.1}/s | overall {:.1}/s | avg {:.2} ms/book ({} {:.2}ms, batch {:.2}ms) | rem ~{} | ETA {}{}",
			self.stage,
			done,
			self.total,
			pct,
			batch_rate,
			overall_rate,
			avg_wall_ms,
			self.work_label,
			avg_work_ms,
			batch_work_ms,
			rem_str,
			eta_str,
			suffix,
		);
	}

	pub fn finish(self, items: usize) -> StageSummary {
		StageSummary {
			stage: self.stage,
			items,
			wall_elapsed: self.start.elapsed(),
			work_elapsed: self.total_work,
		}
	}
}

pub fn print_pipeline_summary(summaries: &[StageSummary], total_elapsed: Duration) {
	if summaries.is_empty() {
		return;
	}
	println!("=== Pipeline Summary ===");
	for s in summaries {
		println!(
			"  {:<6}: {} books in {} ({:.1} books/s, avg {:.2} ms/book, active {:.2} ms/book)",
			s.stage,
			s.items,
			format_duration(s.wall_elapsed.as_secs_f64()),
			s.rate_per_sec(),
			s.avg_wall_ms(),
			s.avg_work_ms(),
		);
	}
	println!("  {:<6}: {}", "total", format_duration(total_elapsed.as_secs_f64()));
}

pub fn format_duration(secs: f64) -> String {
	if !secs.is_finite() || secs < 0.0 {
		return "0s".to_string();
	}
	if secs < 1.0 {
		return format!("{:.2}s", secs);
	}
	let total = secs.round() as u64;
	let hours = total / 3600;
	let mins = (total % 3600) / 60;
	let s = total % 60;
	if hours > 0 {
		format!("{}h {:02}m {:02}s", hours, mins, s)
	} else if mins > 0 {
		format!("{}m {:02}s", mins, s)
	} else {
		format!("{}s", s)
	}
}

fn format_eta_utc(rem_secs: f64) -> String {
	if !rem_secs.is_finite() || rem_secs <= 0.0 {
		return OffsetDateTime::now_utc()
			.format(ETA_FORMAT)
			.unwrap_or_else(|_| "--:--:--".to_string())
			+ "Z";
	}
	// Cap ETA offset at 365 days so checked_add never overflows on tiny initial rates.
	let clamped = rem_secs.min(365.0 * 86_400.0) as i64;
	let now = OffsetDateTime::now_utc();
	let target = now
		.checked_add(time::Duration::seconds(clamped))
		.unwrap_or(now);
	target
		.format(ETA_FORMAT)
		.unwrap_or_else(|_| "--:--:--".to_string())
		+ "Z"
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn test_format_duration() {
		assert_eq!(format_duration(0.45), "0.45s");
		assert_eq!(format_duration(12.0), "12s");
		assert_eq!(format_duration(125.0), "2m 05s");
		assert_eq!(format_duration(3665.0), "1h 01m 05s");
		assert_eq!(format_duration(f64::INFINITY), "0s");
	}

	#[test]
	fn test_stage_summary_averages() {
		let s = StageSummary {
			stage: "embed",
			items: 1000,
			wall_elapsed: Duration::from_secs(4),
			work_elapsed: Duration::from_millis(3500),
		};
		assert!((s.rate_per_sec() - 250.0).abs() < 0.01);
		assert!((s.avg_wall_ms() - 4.0).abs() < 0.01);
		assert!((s.avg_work_ms() - 3.5).abs() < 0.01);
	}
}
