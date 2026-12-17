use std::fmt::Write;

/// A generated Turtle graph and a TriG dataset built from the same blocks.
/// Every compared reader accepts both: RDF 1.1 terms with prefixed names,
/// predicate and object lists, numeric and Boolean shorthand, escapes,
/// language tags, datatypes, blank-node property lists and collections.
pub struct Corpus {
    blocks: usize,
    turtle: String,
    trig: String,
}

impl Corpus {
    const DEFAULT_BLOCKS: usize = 20_000;
    /// The size used when `cargo test --all-targets` runs the benchmark
    /// without `--bench`, as a smoke test.
    const SMOKE_BLOCKS: usize = 8;
    const PREFIXES: &str = "@prefix ex: <http://example.org/vocab#> .\n\
         @prefix res: <http://example.org/resource/> .\n\
         @prefix xsd: <http://www.w3.org/2001/XMLSchema#> .\n";

    pub fn from_env() -> Self {
        let blocks = std::env::var("BENCH_BLOCKS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(if std::env::args().any(|arg| arg == "--bench") {
                Self::DEFAULT_BLOCKS
            } else {
                Self::SMOKE_BLOCKS
            });
        Self::generate(blocks)
    }

    pub fn generate(blocks: usize) -> Self {
        let mut turtle = String::with_capacity(blocks * 500);
        let mut trig = String::with_capacity(blocks * 520);
        turtle.push_str(Self::PREFIXES);
        trig.push_str(Self::PREFIXES);
        let mut block = String::with_capacity(512);
        for index in 0..blocks {
            block.clear();
            Self::block(&mut block, index, blocks);
            turtle.push_str(&block);
            if index % 4 == 0 {
                writeln!(trig, "{{\n{block}}}").unwrap();
            } else {
                writeln!(trig, "res:g{} {{\n{block}}}", index % 17).unwrap();
            }
        }
        Self {
            blocks,
            turtle,
            trig,
        }
    }

    fn block(text: &mut String, index: usize, blocks: usize) {
        writeln!(
            text,
            "res:s{index} a ex:Class{class} ;\n    \
             ex:label \"Resource {index} with \\\"quotes\\\"\\n\"@en , \"Ressource {index}\"@fr ;\n    \
             ex:count {index} ;\n    ex:ratio {index}.5 ;\n    ex:flag true ;\n    \
             ex:typed \"{index}\"^^xsd:long ;\n    \
             ex:link res:s{link} , <http://example.org/other/{index}> ;\n    \
             ex:node [ ex:p{property} \"nested {index}\" ; ex:q _:b{blank} ] ;\n    \
             ex:list ( res:a{member} \"x\" {index} ) .",
            class = index % 7,
            link = index * 7 % blocks,
            property = index % 5,
            blank = index % 100,
            member = index % 3,
        )
        .unwrap();
    }

    pub fn blocks(&self) -> usize {
        self.blocks
    }

    pub fn turtle(&self) -> &str {
        &self.turtle
    }

    pub fn trig(&self) -> &str {
        &self.trig
    }
}
