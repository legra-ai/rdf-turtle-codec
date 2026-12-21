//! The generated files, removed when dropped.

use std::fmt::Write;
use std::path::PathBuf;

/// One generated file and its length, as a directory scan reports it.
pub struct Document {
    pub path: PathBuf,
    pub length: usize,
}

impl Document {
    /// Prefixes and `blocks` resources of 9 statements, about 350 bytes each.
    pub fn text(blocks: usize) -> String {
        let mut text = String::from(
            "@prefix ex: <http://example.org/vocab#> .\n\
             @prefix res: <http://example.org/resource/> .\n\
             @prefix xsd: <http://www.w3.org/2001/XMLSchema#> .\n",
        );
        for index in 0..blocks {
            writeln!(
                text,
                "res:s{index} a ex:Class{class} ;\n    \
                 ex:label \"Resource {index} \\\"quoted\\\"\"@en , \"Ressource {index}\"@fr ;\n    \
                 ex:count {index} ; ex:flag true ;\n    ex:typed \"{index}\"^^xsd:long ;\n    \
                 ex:link <http://example.org/other/{index}> ;\n    \
                 ex:node [ ex:p \"nested {index}\" ] .",
                class = index % 7,
            )
            .expect("a string grows");
        }
        text
    }
}

/// A directory of tiny files and one large one.
pub struct Files {
    directory: PathBuf,
    pub tiny: Vec<Document>,
    pub large: Document,
}

impl Files {
    /// Writes `tiny` files of 1 to 11 blocks and one of `large` blocks.
    pub fn generate(tiny: usize, large: usize) -> Self {
        let directory = std::env::temp_dir().join(format!("rdf-many-files-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("writable temporary directory");
        let write = |name: String, text: &str| {
            let path = directory.join(name);
            std::fs::write(&path, text).expect("writable file");
            Document {
                path,
                length: text.len(),
            }
        };
        let texts: Vec<String> = (1..=11).map(Document::text).collect();
        // A stride coprime to the sizes mixes them.
        let tiny = (0..tiny)
            .map(|index| write(format!("{index:05}"), &texts[index * 7 % 11]))
            .collect();
        let large = write("large".to_owned(), &Document::text(large));
        Self {
            directory,
            tiny,
            large,
        }
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        // A leftover temporary directory harms no result.
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}
