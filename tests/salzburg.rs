//! Local Salzburg validation commands: `benches/data/salzburg/README.md`.

#[path = "salzburg/exact.rs"]
mod exact;
mod support;

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};
use surfer2::{interior_straight_skeleton, Point2, Polygon, Skeleton};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Deserialize)]
struct Fixture {
    file: String,
    family: String,
    vertices: usize,
    holes: usize,
    reflex: usize,
    source_member: String,
    graphml_sha256: String,
    json_sha256: String,
    xz_start: u64,
    xz_end: u64,
}

fn inputs() -> impl Iterator<Item = (Fixture, Result<Polygon>)> {
    let root = Path::new("benches/data/salzburg");
    let fixtures: Vec<Fixture> = csv::Reader::from_path(root.join("manifest.csv"))
        .expect("open Salzburg manifest")
        .deserialize()
        .collect::<csv::Result<_>>()
        .expect("parse Salzburg manifest");
    assert_eq!(fixtures.len(), 50, "incomplete Salzburg manifest");
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .new_agent();
    fixtures.into_iter().map(move |fixture| {
        let polygon = fixture.load(root, &agent);
        (fixture, polygon)
    })
}

#[test]
#[ignore = "local only: downloads missing Salzburg polygons from Zenodo"]
fn salzburg() {
    for (fixture, polygon) in inputs() {
        let polygon = polygon.unwrap_or_else(|e| panic!("{}: {e}", fixture.file));
        assert_eq!(
            polygon.vertices().len(),
            fixture.vertices,
            "{}",
            fixture.file
        );
        assert_eq!(
            polygon.ring_offsets().len(),
            fixture.holes + 2,
            "{}",
            fixture.file
        );
        let skeleton = interior_straight_skeleton(&polygon)
            .unwrap_or_else(|e| panic!("{}: {e}", fixture.file));
        check_topology(&skeleton, &fixture);
    }
}

#[test]
#[ignore = "export unit-weight GraphML for regenerating exact references"]
fn export_graphml() -> Result<()> {
    let dir = Path::new("target/salzburg");
    fs::create_dir_all(dir)?;
    for (fixture, polygon) in inputs() {
        let polygon = polygon?;
        let path = dir.join(fixture.file).with_extension("graphml");
        let mut out = std::io::BufWriter::new(File::create(path)?);
        writeln!(
            out,
            r#"<graphml xmlns="http://graphml.graphdrawing.org/xmlns">
<key attr.name="vertex-coordinate-x" attr.type="string" for="node" id="x"/>
<key attr.name="vertex-coordinate-y" attr.type="string" for="node" id="y"/>
<graph edgedefault="undirected">"#
        )?;
        for (i, p) in polygon.vertices().iter().enumerate() {
            writeln!(
                out,
                r#"<node id="{i}"><data key="x">{}</data><data key="y">{}</data></node>"#,
                p.x, p.y
            )?;
        }
        for ring in polygon.ring_offsets().windows(2) {
            for i in ring[0]..ring[1] {
                let j = if i + 1 == ring[1] { ring[0] } else { i + 1 };
                writeln!(out, r#"<edge source="{i}" target="{j}"/>"#)?;
            }
        }
        writeln!(out, "</graph></graphml>")?;
        out.flush()?;
    }
    Ok(())
}

fn check_topology(sk: &Skeleton, fixture: &Fixture) {
    let mut graph = HashMap::<_, Vec<_>>::new();
    let mut corners = HashSet::new();
    for arc in sk.finite_segments() {
        let (a, b) = (arc.start_node(), arc.end_node());
        graph.entry(a).or_default().push(b);
        graph.entry(b).or_default().push(a);
        if arc.start_time == 0. {
            corners.insert(a);
        }
    }
    let file = &fixture.file;
    assert_eq!(corners.len(), fixture.vertices, "{file}: missing corner");
    let mut stack = vec![*corners.iter().next().expect("polygon has corners")];
    let mut seen = HashSet::new();
    while let Some(node) = stack.pop() {
        if seen.insert(node) {
            stack.extend(&graph[&node]);
        }
    }
    assert_eq!(seen.len(), sk.node_count(), "{file}: disconnected");
    assert_eq!(
        sk.segment_count() + 1,
        sk.node_count() + fixture.holes,
        "{file}: cycle count"
    );
}

impl Fixture {
    fn load(&self, root: &Path, agent: &ureq::Agent) -> Result<Polygon> {
        let path = root.join(&self.file);
        let cached = path.try_exists()?;
        let bytes = if cached {
            fs::read(&path)?
        } else {
            self.download(agent)?
        };
        if format!("{:x}", Sha256::digest(&bytes)) != self.json_sha256 {
            return Err("GeoJSON checksum mismatch".into());
        }
        if !cached {
            File::create_new(path)?.write_all(&bytes)?;
        }
        let mut json: serde_json::Value = serde_json::from_slice(&bytes)?;
        let rings: Vec<Vec<[f64; 2]>> =
            serde_json::from_value(json["features"][0]["geometry"]["coordinates"].take())?;
        let mut points = rings
            .into_iter()
            .map(|ring| ring.into_iter().map(Point2::from_array).collect());
        Ok(Polygon::new(
            points.next().ok_or("missing shell")?,
            points.collect(),
        )?)
    }

    fn download(&self, agent: &ureq::Agent) -> Result<Vec<u8>> {
        let (directory, _) = self
            .source_member
            .rsplit_once('/')
            .ok_or("missing archive")?;
        let archive = directory.replace('/', "--");
        let url = format!("https://zenodo.org/api/records/3784789/files/{archive}.zip/content");
        // The ZIP stores each XZ stream verbatim. Request only its payload.
        let mut retries = 0;
        let mut response = loop {
            let result = agent
                .get(&url)
                .header("Range", format!("bytes={}-{}", self.xz_start, self.xz_end))
                .call();
            match result {
                Err(ureq::Error::StatusCode(502..=504) | ureq::Error::Timeout(_))
                    if retries < 2 =>
                {
                    retries += 1;
                }
                other => break other?,
            }
        };
        if response.status() != 206 {
            return Err(format!("expected partial content, got {}", response.status()).into());
        }
        let length = self.xz_end - self.xz_start + 1;
        let compressed = response
            .body_mut()
            .with_config()
            .limit(length + 1)
            .read_to_vec()?;
        if u64::try_from(compressed.len())? != length {
            return Err("unexpected Zenodo byte range length".into());
        }
        let mut xml = Vec::new();
        lzma_rs::xz_decompress(&mut compressed.as_slice(), &mut xml)?;
        if format!("{:x}", Sha256::digest(&xml)) != self.graphml_sha256 {
            return Err("GraphML checksum mismatch".into());
        }
        let rings = polygon_rings(&xml)?;
        // Preserve the key order and terminal newline of the frozen fixtures.
        let Self {
            vertices,
            holes,
            reflex,
            ..
        } = self;
        let mut json = format!(
            r#"{{"type":"FeatureCollection","features":[{{"type":"Feature","properties":{{"vertices":{vertices},"holes":{holes},"reflex":{reflex}}},"geometry":{{"type":"Polygon","coordinates":"#
        ).into_bytes();
        serde_json::to_writer(&mut json, &rings)?;
        json.extend_from_slice(b"}}]}\n");
        Ok(json)
    }
}

fn polygon_rings(xml: &[u8]) -> Result<Vec<Vec<[f64; 2]>>> {
    let graph = support::graphml::read_graphml_bytes(xml)?;
    let mut neighbors = vec![Vec::new(); graph.vertices.len()];
    for edge in graph.edges {
        let [a, b] = edge.vertices;
        neighbors[a].push(b);
        neighbors[b].push(a);
    }
    let mut cycles = Vec::new();
    // Nodes appear in numeric order. Keep the lowest ID first when reversing.
    for start in 0..neighbors.len() {
        if neighbors[start].is_empty() {
            continue;
        }
        let mut ring = Vec::new();
        let (mut previous, mut current) = (start, start);
        loop {
            let point = graph.vertices[current];
            ring.push([point.x, point.y]);
            let &[a, b] = neighbors[current].as_slice() else {
                return Err("expected disjoint polygon cycles".into());
            };
            neighbors[current].clear();
            (previous, current) = (current, if a == previous { b } else { a });
            if current == start {
                break;
            }
        }
        ring.push(ring[0]);
        let area: f64 = ring
            .windows(2)
            .map(|pair| pair[0][0] * pair[1][1] - pair[0][1] * pair[1][0])
            .sum();
        cycles.push((area, ring));
    }
    cycles.sort_by(|a, b| b.0.abs().total_cmp(&a.0.abs()));
    Ok(cycles
        .into_iter()
        .enumerate()
        .map(|(i, (area, mut ring))| {
            if (area < 0.) != (i > 0) {
                ring.reverse();
            }
            ring
        })
        .collect())
}
