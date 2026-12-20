//! Reader and writer throughput and peak heap use against the Rust crates
//! that read or write Turtle and TriG: oxttl, rio_turtle, sophia_turtle and
//! turtle-syntax (Turtle reader only), plus the readers oxixml-turtle,
//! rdf-reader-turtle/-trig, purrdf-rdf and turtle-syntax-next.
//!
//! Run with `cargo bench --bench comparison`. `BENCH_BLOCKS` sets the size
//! of the generated documents; without `--bench`, as under `cargo test`, a
//! small corpus runs as a smoke test. `BENCH_SUBJECT=<index>` runs only that
//! subject repeatedly, for a profiler. `BENCH_ONLY=<text>` measures only the
//! subjects whose label contains it. `BENCH_RESULTS=<path>` also writes the
//! measurements as TSV for `scripts/competitor_watch.py`.

mod borrowed;
mod corpus;
mod measure;
mod newcomers;
mod ours;
mod rio;
mod rivals;
mod sink;
mod subjects;

use measure::{Measurement, PeakAllocator, Results};
use subjects::{Operation, Subject};

#[global_allocator]
static ALLOCATOR: PeakAllocator = PeakAllocator::new();

fn main() {
    let corpus = corpus::Corpus::from_env();
    println!(
        "corpus: {} blocks, {} Turtle bytes, {} TriG bytes",
        corpus.blocks(),
        corpus.turtle().len(),
        corpus.trig().len(),
    );
    if let Some(subject) = Subject::from_env() {
        let repeat = std::env::var("BENCH_REPEAT")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(10);
        let input = subject.prepare(&corpus);
        for _ in 0..repeat {
            subject.execute(&input, &corpus);
        }
        return;
    }
    println!("{}", Measurement::HEADER);
    let only = std::env::var("BENCH_ONLY").unwrap_or_default();
    let measurements: Vec<Measurement> = Subject::all()
        .filter(|subject| subject.label().contains(&only))
        .map(|subject| {
            let measurement = Measurement::take(&ALLOCATOR, subject, &corpus);
            println!("{measurement}");
            measurement
        })
        .collect();
    for operation in Operation::ALL {
        let mut results = measurements
            .iter()
            .filter(|measurement| measurement.operation() == operation)
            .map(|measurement| (measurement.label(), measurement.result()));
        let Some((_, expected)) = results.next() else {
            continue; // left out by `BENCH_ONLY`
        };
        for (label, result) in results {
            assert_eq!(result, expected, "{label} disagrees on the statement count");
        }
    }
    for subject in Subject::all().filter(|subject| matches!(subject.operation, Operation::Write(_)))
    {
        let expected = Subject {
            operation: Operation::Read(subject.operation.format()),
            library: subjects::Library::Oxttl,
        }
        .run(&corpus);
        assert_eq!(
            subject.verify(&corpus),
            expected,
            "{} output",
            subject.label()
        );
    }
    Results::from_env().write(&measurements);
}
