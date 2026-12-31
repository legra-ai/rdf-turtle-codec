//! Read many tiny files and one large one under different memory budgets.
//!
//! `cargo bench --bench many_files` generates the files in the temporary
//! directory and removes them afterwards. Without `--bench` a small set is
//! read once. Files are read one after another through `tokio::fs`, each
//! way of reading in turn, so that a change in the machine's speed meets
//! all of them alike; the best of the rounds counts.

#[path = "../../tests/long_namespaces/allocator.rs"]
mod allocator;
mod files;
mod subjects;

use std::time::Instant;

use allocator::Counting;
use files::{Document, Files};
use rdf_turtle_codec::ReaderBuffers;
use subjects::Subject;
use tokio::runtime::{Builder, Runtime};

#[global_allocator]
static ALLOCATOR: Counting = Counting::new();

/// The size of the generated set and how often it is read.
struct Run {
    runtime: Runtime,
    tiny_files: usize,
    large_blocks: usize,
    repeats: usize,
    rounds: usize,
}

impl Run {
    const BUDGETS: [usize; 8] = [512, 1024, 2048, 4096, 16384, 65536, 262_144, 1 << 20];

    fn new(full: bool) -> Self {
        let runtime = Builder::new_current_thread().build().expect("a runtime");
        let (tiny_files, large_blocks, repeats, rounds) = if full {
            (10_000, 40_000, 1000, 7)
        } else {
            (22, 100, 1, 1)
        };
        Self {
            runtime,
            tiny_files,
            large_blocks,
            repeats,
            rounds,
        }
    }

    /// Prints the best time, peak heap and allocations of every subject.
    fn compare(&self, title: &str, subjects: &[Subject], work: impl Fn(Subject) -> usize) {
        println!(
            "\n{title:<42} {:>10} {:>12} {:>12}",
            "best ms", "peak bytes", "allocations"
        );
        let mut best = vec![f64::INFINITY; subjects.len()];
        let mut heap = vec![(0, 0); subjects.len()];
        let mut expected = None;
        for _ in 0..self.rounds {
            for (index, subject) in subjects.iter().enumerate() {
                let mut statements = 0;
                let mut time = 0.0;
                let (peak, count, _) = ALLOCATOR.observe(|| {
                    let start = Instant::now();
                    statements = work(*subject);
                    time = start.elapsed().as_secs_f64() * 1e3;
                });
                heap[index] = (peak, count);
                best[index] = best[index].min(time);
                assert_eq!(*expected.get_or_insert(statements), statements);
            }
        }
        for ((subject, best), (peak, count)) in subjects.iter().zip(best).zip(heap) {
            let label = format!("{} ({})", subject.label, subject.budget.bytes());
            println!("{label:<42} {best:>10.2} {peak:>12} {count:>12}");
        }
    }

    fn execute(&self) {
        let files = Files::generate(self.tiny_files, self.large_blocks);
        let documents: Vec<String> = (1..=11).map(Document::text).collect();
        let large = Document::text(self.large_blocks);
        let bytes: usize = files.tiny.iter().map(|file| file.length).sum();
        println!(
            "{} tiny files of {bytes} bytes, one large file of {} bytes",
            files.tiny.len(),
            large.len()
        );
        self.compare(
            "tiny, in memory",
            &[Subject::NEW, Subject::REUSED],
            |subject| {
                self.runtime.block_on(async {
                    let mut buffers = ReaderBuffers::new();
                    let mut statements = 0;
                    for text in (0..self.repeats).flat_map(|_| &documents) {
                        statements += subject
                            .read(text.as_bytes(), text.len(), &mut buffers)
                            .await;
                    }
                    statements
                })
            },
        );
        self.compare("tiny, tokio::fs", &Subject::FILES, |subject| {
            self.runtime.block_on(async {
                let mut buffers = ReaderBuffers::new();
                let mut statements = 0;
                for file in &files.tiny {
                    statements += subject.read_file(file, &mut buffers).await;
                }
                statements
            })
        });
        let budgets = Self::BUDGETS.map(Subject::budgeted);
        self.compare("large, in memory", &budgets, |subject| {
            let mut buffers = ReaderBuffers::new();
            let read = subject.read(large.as_bytes(), large.len(), &mut buffers);
            self.runtime.block_on(read)
        });
        self.compare("large, tokio::fs", &budgets, |subject| {
            let mut buffers = ReaderBuffers::new();
            self.runtime
                .block_on(subject.read_file(&files.large, &mut buffers))
        });
    }
}

fn main() {
    Run::new(std::env::args().any(|argument| argument == "--bench")).execute();
}
