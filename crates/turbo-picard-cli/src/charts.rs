use std::fmt::Write as _;
use std::fs;

const RESOLUTION: usize = 820;
const LEFT: f64 = 91.0;
const RIGHT: f64 = 736.0;
const BOTTOM: f64 = 135.0;
const TOP: f64 = 381.0;
const INK: &str = "0.055 0.18 0.16";
const MUTED: &str = "0.29 0.38 0.37";
const RULE: &str = "0.83 0.87 0.85";
const COLORS: [&str; 5] = [
    "0.00 0.43 0.35",
    "0.18 0.34 0.73",
    "0.79 0.30 0.10",
    "0.56 0.26 0.65",
    "0.36 0.39 0.42",
];
const DASHES: [&str; 5] = ["[]", "[6 3]", "[2 2]", "[7 2 2 2]", "[1 3]"];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chart {
    Insert,
    Length,
    Quality,
    Cycle,
    Bases,
    Gc,
    Rna,
}

#[derive(Clone, Copy)]
struct Spec {
    command: &'static str,
    title: &'static str,
    x_axis: &'static str,
    y_axis: &'static str,
    source: &'static str,
    note: &'static str,
}

impl Chart {
    fn spec(self) -> Spec {
        match self {
            Self::Insert => Spec {
                command: "CollectInsertSizeMetrics",
                title: "Insert size by pair orientation",
                x_axis: "Insert size (bp)",
                y_axis: "Read pairs",
                source: "insert_size",
                note: "All reads, with the same orientation filters and tail trimming as the metrics histogram.",
            },
            Self::Length => Spec {
                command: "CollectAlignmentSummaryMetrics",
                title: "Read lengths",
                x_axis: "Length (bp)",
                y_axis: "Reads",
                source: "READ_LENGTH",
                note: "Total and aligned lengths come from the read-length histogram in the alignment summary.",
            },
            Self::Quality => Spec {
                command: "QualityScoreDistribution",
                title: "Base quality distribution",
                x_axis: "Phred quality score",
                y_axis: "Bases",
                source: "QUALITY",
                note: "Each bar counts bases with the indicated quality score. Original qualities appear when supplied.",
            },
            Self::Cycle => Spec {
                command: "MeanQualityByCycle",
                title: "Mean quality by cycle",
                x_axis: "Cycle",
                y_axis: "Mean Phred score",
                source: "CYCLE",
                note: "Cycles follow the metrics histogram. For paired reads, second-end cycles follow the first end.",
            },
            Self::Bases => Spec {
                command: "CollectBaseDistributionByCycle",
                title: "Base composition by cycle",
                x_axis: "Cycle",
                y_axis: "Share of bases (%)",
                source: "READ_END",
                note: "Each percentage uses the bases observed at that cycle. N includes uncalled bases.",
            },
            Self::Gc => Spec {
                command: "CollectGcBiasMetrics",
                title: "Coverage by GC content",
                x_axis: "GC content (%)",
                y_axis: "Normalized coverage",
                source: "ACCUMULATION_LEVEL",
                note: "The dashed rule marks mean coverage. GC bins without reference windows are omitted.",
            },
            Self::Rna => Spec {
                command: "CollectRnaSeqMetrics",
                title: "Transcript coverage",
                x_axis: "Normalized position, 5' to 3' (%)",
                y_axis: "Normalized coverage",
                source: "normalized_position",
                note: "The first four coverage columns are shown in file order. Unit names are omitted.",
            },
        }
    }

    fn bars(self) -> bool {
        matches!(self, Self::Insert | Self::Length | Self::Quality)
    }

    fn series(self, labels: &[&str]) -> Vec<Series> {
        if self == Self::Gc {
            return vec![Series::new("All reads", 6), Series::new("Unique reads", 6)];
        }
        let mut result = Vec::new();
        for (i, label) in labels.iter().enumerate().skip(1) {
            let name = match (self, *label) {
                (Self::Insert, "All_Reads.fr_count") => "FR",
                (Self::Insert, "All_Reads.rf_count") => "RF",
                (Self::Insert, "All_Reads.tandem_count") => "Tandem",
                (Self::Length, "PAIRED_TOTAL_LENGTH_COUNT") => "Paired total",
                (Self::Length, "PAIRED_ALIGNED_LENGTH_COUNT") => "Paired aligned",
                (Self::Length, "UNPAIRED_TOTAL_LENGTH_COUNT") => "Unpaired total",
                (Self::Length, "UNPAIRED_ALIGNED_LENGTH_COUNT") => "Unpaired aligned",
                (Self::Quality, "COUNT_OF_Q") | (Self::Cycle, "MEAN_QUALITY") => "Reported",
                (Self::Quality, "COUNT_OF_OQ") | (Self::Cycle, "MEAN_ORIGINAL_QUALITY") => {
                    "Original"
                }
                (Self::Bases, "PCT_A") => "Adenine",
                (Self::Bases, "PCT_C") => "Cytosine",
                (Self::Bases, "PCT_G") => "Guanine",
                (Self::Bases, "PCT_T") => "Thymine",
                (Self::Bases, "PCT_N") => "N",
                (Self::Rna, _) if i <= 4 => ["Column 2", "Column 3", "Column 4", "Column 5"][i - 1],
                _ => continue,
            };
            if !result.iter().any(|entry: &Series| entry.name == name) {
                result.push(Series::new(name, i));
            }
        }
        result
    }

    fn plots(self, text: &str) -> Vec<Plot> {
        let spec = self.spec();
        let mut lines = text.lines();
        let headings: Vec<_> = lines
            .find(|row| row.split('\t').next() == Some(spec.source))
            .unwrap_or_default()
            .split('\t')
            .collect();
        let mut plots = vec![Plot::new(self, self.series(&headings))];
        if self == Self::Bases {
            plots.push(Plot::new(self, self.series(&headings)));
        }
        let rows = lines.take_while(|row| !row.is_empty() && !row.starts_with('#'));
        let x_col = match self {
            Self::Bases => 1,
            Self::Gc => 2,
            _ => 0,
        };
        let row_fields = |row: &str| {
            let idx = usize::from(self == Self::Bases && row.starts_with("2\t"));
            let x = row.split('\t').nth(x_col)?.parse::<u32>().ok()?;
            Some((idx, x))
        };
        for (i, x) in rows.clone().filter_map(row_fields) {
            plots[i].lo = plots[i].lo.min(x);
            plots[i].hi = plots[i].hi.max(x);
        }
        for row in rows {
            let Some((page, x)) = row_fields(row) else {
                continue;
            };
            let plot = &mut plots[page];
            let mut cells = [""; 7];
            for (dest, field) in cells.iter_mut().zip(row.split('\t')) {
                *dest = field;
            }
            if self == Self::Gc && cells[3] == "0" {
                continue;
            }
            let slot = plot.slot(x);
            for (index, series) in plot.series.iter_mut().enumerate() {
                if self == Self::Gc && cells[1] != ["ALL", "UNIQUE"][index] {
                    continue;
                }
                if let Some(y) = cells
                    .get(series.column)
                    .and_then(|cell| cell.parse::<f64>().ok())
                    .filter(|value| value.is_finite() && *value >= 0.0)
                {
                    series.observe(slot, Point { x, y });
                }
            }
        }
        for (i, plot) in plots.iter_mut().enumerate() {
            if self == Self::Bases {
                plot.end = Some(i + 1);
            }
            plot.series.retain(|s| s.peak.is_some());
        }
        plots.retain(|plot| !plot.series.is_empty());
        if plots.is_empty() {
            plots.push(Plot::new(self, Vec::new()));
        }
        plots
    }

    pub(crate) fn write(self, path: &str, metrics: &str) -> Result<(), String> {
        let plots = self.plots(metrics);
        let pages: Vec<_> = plots
            .iter()
            .enumerate()
            .map(|(i, plot)| plot.render(i + 1, plots.len()))
            .collect();
        fs::write(path, pdf(self.spec().command, &pages))
            .map_err(|e| format!("cannot write chart {path}: {e}"))
    }

    pub(crate) fn write_metrics(
        self,
        output: &str,
        metrics: &str,
        chart: Option<&str>,
    ) -> Result<(), String> {
        fs::write(output, metrics).map_err(|error| error.to_string())?;
        if let Some(path) = chart {
            self.write(path, metrics)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Point {
    x: u32,
    y: f64,
}

#[derive(Clone, Copy)]
struct Bucket {
    first: Point,
    last: Point,
    low: f64,
    high: f64,
}

struct Series {
    name: &'static str,
    column: usize,
    peak: Option<Point>,
    buckets: Vec<Option<Bucket>>,
}

impl Series {
    fn new(name: &'static str, column: usize) -> Self {
        Self {
            name,
            column,
            peak: None,
            buckets: vec![None; RESOLUTION],
        }
    }

    fn observe(&mut self, slot: usize, p: Point) {
        let value = self.buckets[slot].get_or_insert(Bucket {
            first: p,
            last: p,
            low: p.y,
            high: p.y,
        });
        value.low = value.low.min(p.y);
        value.high = value.high.max(p.y);
        value.last = p;
        if self.peak.is_none_or(|peak| p.y > peak.y) {
            self.peak = Some(p);
        }
    }
}

struct Plot {
    chart: Chart,
    series: Vec<Series>,
    lo: u32,
    hi: u32,
    end: Option<usize>,
}

impl Plot {
    fn new(chart: Chart, series: Vec<Series>) -> Self {
        let fixed = matches!(chart, Chart::Gc | Chart::Rna);
        Self {
            chart,
            series,
            lo: if fixed { 0 } else { u32::MAX },
            hi: if fixed { 100 } else { 0 },
            end: None,
        }
    }

    fn span(&self) -> u32 {
        self.hi.saturating_sub(self.lo)
    }

    fn slot(&self, x: u32) -> usize {
        let index =
            u64::from(x - self.lo) * (RESOLUTION as u64 - 1) / u64::from(self.span().max(1));
        usize::try_from(index).unwrap_or_default()
    }

    fn x(&self, value: u32) -> f64 {
        let (a, b) = if self.chart.bars() {
            (0.5, 1.0)
        } else {
            (0.0, 0.0)
        };
        let ratio = if self.span() == 0 {
            0.5
        } else {
            (f64::from(value - self.lo) + a) / (f64::from(self.span()) + b)
        };
        LEFT + (RIGHT - LEFT) * ratio
    }

    fn ceiling(&self) -> f64 {
        if self.chart == Chart::Bases {
            return 100.0;
        }
        let max = self
            .series
            .iter()
            .filter_map(|s| s.peak)
            .map(|p| p.y)
            .fold(1.0_f64, f64::max);
        let scale = 10_f64.powf(max.log10().floor());
        [1.0, 1.2, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0]
            .into_iter()
            .map(|step| step * scale)
            .find(|&n| n >= max)
            .unwrap_or(max)
    }

    fn render(&self, page: usize, total: usize) -> String {
        let spec = self.chart.spec();
        let mut c = Canvas(String::new());
        c.rect(0., 0., 792., 558., "0.975 0.980 0.966");
        c.rect(0., 553., 792., 5., COLORS[0]);
        c.rect(35., 511., 23., 23., INK);
        c.text(40., 517., 12., "B", "0.82 0.97 0.59", ">>");
        c.text(68., 517., 15., "B", INK, "Turbo Picard");
        c.text(187., 518., 10., "M", MUTED, "QUALITY CONTROL");
        c.text(
            680.,
            518.,
            10.,
            "M",
            MUTED,
            &format!("{page:02} / {total:02}"),
        );
        c.text(35., 469., 27., "B", INK, spec.title);
        if let Some(end) = self.end {
            c.text(692., 470., 14., "B", COLORS[0], &format!("Read {end}"));
        }
        c.text(36., 447., 11.5, "R", MUTED, spec.note);
        c.rect(35., 76., 722., 351., "1 1 1");
        if self.series.is_empty() {
            c.text(280., 264., 18., "B", INK, "No observations to plot");
            c.text(
                213.,
                238.,
                11.,
                "R",
                MUTED,
                "Check the input, eligibility filters and accompanying metrics table.",
            );
        } else {
            let ceiling = self.ceiling();
            let y = |v: f64| BOTTOM + v / ceiling * (TOP - BOTTOM);
            c.text(LEFT, 402., 11., "B", INK, spec.y_axis);
            let steps: u32 = if self.chart.bars() {
                [5, 4, 3, 2, 1]
                    .into_iter()
                    .find(|&n| (ceiling / f64::from(n)).fract().abs() < 1e-8)
                    .unwrap_or(1)
            } else if self.chart == Chart::Bases {
                4
            } else {
                5
            };
            for i in 0..=steps {
                let v = f64::from(i) / f64::from(steps) * ceiling;
                let label = self.label(v);
                c.text(
                    LEFT - 11. - 5.4 * label.len() as f64,
                    y(v) - 3.,
                    9.,
                    "M",
                    MUTED,
                    &label,
                );
                c.rule(LEFT, y(v), RIGHT, y(v), if i == 0 { MUTED } else { RULE });
            }
            if matches!(self.chart, Chart::Gc | Chart::Rna) {
                c.0.push_str("[4 4] 0 d\n");
                c.rule(LEFT, y(1.), RIGHT, y(1.), MUTED);
                c.0.push_str("[] 0 d\n");
            }
            let ticks = self.span().min(6);
            for i in 0..=ticks {
                let offset = (u64::from(self.span()) * u64::from(i) + u64::from(ticks / 2))
                    / u64::from(ticks.max(1));
                let at = self.lo + u32::try_from(offset).unwrap_or_default();
                let label = at.to_string();
                let x = self.x(at);
                c.rule(x, BOTTOM, x, BOTTOM - 4., MUTED);
                c.text(x - 2.85 * label.len() as f64, 117., 9.5, "M", MUTED, &label);
            }
            c.text(
                409. - spec.x_axis.len() as f64 * 2.6,
                90.,
                11.,
                "B",
                INK,
                spec.x_axis,
            );
            for (i, series) in self.series.iter().enumerate() {
                let color = COLORS[i];
                let key_x = 38. + 718. * i as f64 / self.series.len() as f64;
                let dash = if self.chart.bars() { "[]" } else { DASHES[i] };
                let _ = writeln!(
                    c.0,
                    "{dash} 0 d\n{color} RG 2.2 w {key_x:.2} 54 m {:.2} 54 l S",
                    key_x + 19.
                );
                c.text(key_x + 25., 50., 11., "B", INK, series.name);
                if let Some(peak) = series.peak {
                    c.text(
                        key_x,
                        34.,
                        9.5,
                        "M",
                        MUTED,
                        &format!("Peak {} at {}", self.label(peak.y), peak.x),
                    );
                }
                let _ = writeln!(c.0, "q {color} RG {color} rg 1.65 w 1 J 1 j");
                let mut previous: Option<Point> = None;
                let spacing = (RIGHT - LEFT) / (1. + f64::from(self.span()));
                let width = (spacing * 0.86).clamp(0.7, 40.) / self.series.len() as f64;
                for cell in series.buckets.iter().flatten() {
                    let x = self.x(cell.first.x);
                    if self.chart.bars() {
                        if cell.high > 0. {
                            let a = x + width * (i as f64 - self.series.len() as f64 / 2.);
                            c.rect(a, BOTTOM, width * 0.93, y(cell.high) - BOTTOM, color);
                        }
                    } else {
                        if let Some(prev) = previous
                            && prev.x.checked_add(1) == Some(cell.first.x)
                        {
                            let _ = writeln!(
                                c.0,
                                "{:.2} {:.2} m {x:.2} {:.2} l S",
                                self.x(prev.x),
                                y(prev.y),
                                y(cell.first.y)
                            );
                        } else {
                            c.rect(x - 1.7, y(cell.first.y) - 1.7, 3.4, 3.4, color);
                        }
                        if cell.first.x != cell.last.x {
                            let _ = writeln!(
                                c.0,
                                "{x:.2} {:.2} m {x:.2} {:.2} l S",
                                y(cell.low),
                                y(cell.high)
                            );
                        }
                        if self.span() < 35 {
                            c.rect(x - 1.8, y(cell.last.y) - 1.8, 3.6, 3.6, color);
                        }
                    }
                    previous = Some(cell.last);
                }
                c.0.push_str("Q\n[] 0 d\n");
            }
        }
        let dense = !self.series.is_empty() && u64::from(self.span()) >= RESOLUTION as u64;
        let method = if dense && self.chart.bars() {
            "Dense histogram. Each display column preserves the highest count per series."
        } else if dense {
            "Dense trace. Each display column preserves the minimum and maximum."
        } else {
            "Values follow the printed metrics. Use the table for exact measurements."
        };
        c.text(36., 12., 8.5, "R", MUTED, method);
        c.text(
            630.,
            12.,
            8.5,
            "M",
            MUTED,
            concat!("TURBO PICARD  /  ", env!("CARGO_PKG_VERSION")),
        );
        c.0
    }

    fn label(&self, v: f64) -> String {
        let mut label = if v >= 1e9 {
            format!("{:.2}B", v / 1e9)
        } else if v >= 1e6 {
            format!("{:.2}M", v / 1e6)
        } else if v >= 10_000. {
            format!("{:.1}k", v / 1000.)
        } else if v > 0. && v < 0.001 {
            format!("{v:.1e}")
        } else {
            format!("{v:.3}")
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_string()
        };
        if self.chart == Chart::Bases {
            label.push('%');
        }
        label
    }
}

struct Canvas(String);

impl Canvas {
    fn text(&mut self, x: f64, y: f64, size: f64, font: &str, color: &str, value: &str) {
        let escaped = value
            .replace('\\', "\\\\")
            .replace('(', "\\(")
            .replace(')', "\\)");
        let _ = writeln!(
            self.0,
            "BT /{font} {size} Tf {color} rg {x:.2} {y:.2} Td ({escaped}) Tj ET"
        );
    }

    fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, color: &str) {
        let _ = writeln!(self.0, "{color} rg {x:.2} {y:.2} {w:.2} {h:.2} re f");
    }

    fn rule(&mut self, x: f64, y: f64, u: f64, v: f64, color: &str) {
        let _ = writeln!(
            self.0,
            "{color} RG 0.65 w {x:.2} {y:.2} m {u:.2} {v:.2} l S"
        );
    }
}

fn pdf(command: &str, pages: &[String]) -> String {
    let kids = (0..pages.len())
        .map(|i| format!("{} 0 R", 7 + 2 * i))
        .collect::<Vec<_>>()
        .join(" ");
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", pages.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>".to_string(),
        format!(
            "<< /Title ({command} summary chart) /Creator (Turbo Picard {}) >>",
            env!("CARGO_PKG_VERSION")
        ),
    ];
    for page in pages {
        let content = objects.len() + 2;
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 792 558] /Resources << /Font << /R 3 0 R /B 4 0 R /M 5 0 R >> >> /Contents {content} 0 R >>"
        ));
        objects.push(format!(
            "<< /Length {} >>\nstream\n{page}endstream",
            page.len()
        ));
    }
    let mut result = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(result.len());
        let _ = write!(result, "{} 0 obj\n{object}\nendobj\n", i + 1);
    }
    let start = result.len();
    let size = objects.len() + 1;
    let _ = write!(result, "xref\n0 {size}\n0000000000 65535 f \n");
    for offset in offsets {
        let _ = writeln!(result, "{offset:010} 00000 n ");
    }
    let _ = write!(
        result,
        "trailer\n<< /Size {size} /Root 1 0 R /Info 6 0 R >>\nstartxref\n{start}\n%%EOF\n"
    );
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_preserves_true_zeroes_and_excludes_bins_without_windows() {
        let table = concat!(
            "ACCUMULATION_LEVEL\tREADS_USED\tGC\tWINDOWS\tREAD_STARTS\tMEAN_BASE_QUALITY\tNORMALIZED_COVERAGE\n",
            "All Reads\tALL\t10\t0\t0\t0\t0\n",
            "All Reads\tALL\t11\t17\t0\t0\t0\n",
            "All Reads\tALL\t12\t82\t12\t32\t1.05\n",
            "All Reads\tUNIQUE\t12\t82\t11\t31\t0.91\n",
        );
        let plots = Chart::Gc.plots(table);
        let plot = &plots[0];
        let all = &plot.series[0];
        assert_eq!(all.peak, Some(Point { x: 12, y: 1.05 }));
        assert_eq!(plot.series[1].peak, Some(Point { x: 12, y: 0.91 }));
        assert!(all.buckets[plot.slot(10)].is_none());
        assert_eq!(
            all.buckets[plot.slot(11)].unwrap().last,
            Point { x: 11, y: 0.0 }
        );
    }

    #[test]
    fn annotations_never_change_insert_counts_or_leak_unit_labels() {
        let table = "insert_size\tAll_Reads.fr_count\tAll_Reads.rf_count\tsecret.fr_count\n28\t5\t3\t5\n31\t0\t4\t0\n";
        let plots = Chart::Insert.plots(table);
        let plot = &plots[0];
        assert_eq!(plot.series.len(), 2);
        assert_eq!(plot.series[0].peak, Some(Point { x: 28, y: 5.0 }));
        assert_eq!(plot.series[1].peak, Some(Point { x: 31, y: 4.0 }));
        assert!(!plot.render(1, 1).contains("secret"));

        let transcript = Chart::Rna
            .plots("normalized_position\tsecret.normalized_coverage\n12\t?\n13\t1.3427\n");
        assert_eq!(
            transcript[0].series[0].peak,
            Some(Point { x: 13, y: 1.3427 })
        );
        assert!(!transcript[0].render(1, 1).contains("secret"));
    }

    #[test]
    fn cycle_gaps_stay_missing_and_the_two_ends_keep_separate_axes() {
        let cycles = Chart::Cycle
            .plots("CYCLE\tMEAN_QUALITY\tMEAN_ORIGINAL_QUALITY\n1\t10\t3\n2\t?\t4\n3\t32\t?\n");
        assert!(cycles[0].series[0].buckets[cycles[0].slot(2)].is_none());
        assert_eq!(cycles[0].series[1].peak, Some(Point { x: 2, y: 4.0 }));
        let bases = Chart::Bases.plots("READ_END\tCYCLE\tPCT_A\tPCT_C\tPCT_G\tPCT_T\tPCT_N\n1\t1\t0\t100\t0\t0\t0\n2\t1\t0\t0\t0\t50\t50\n2\t2\t0\t0\t0\t0\t100\n");
        assert_eq!(bases.len(), 2);
        assert_eq!(bases[0].hi, 1);
        assert_eq!(bases[1].hi, 2);
        assert_eq!(bases[0].series[1].peak, Some(Point { x: 1, y: 100.0 }));
        assert_eq!(bases[1].series[4].peak, Some(Point { x: 2, y: 100.0 }));
    }

    #[test]
    fn dense_plots_preserve_extrema_and_bound_the_geometry() {
        let mut table = String::from("CYCLE\tMEAN_QUALITY\n");
        for i in 1..=100_000 {
            let value = match i {
                511 => 1,
                512 => 55,
                _ => 18,
            };
            writeln!(table, "{i}\t{value}").unwrap();
        }
        let plots = Chart::Cycle.plots(&table);
        let plot = &plots[0];
        let series = &plot.series[0];
        assert_eq!(series.peak, Some(Point { x: 512, y: 55.0 }));
        let cell = series.buckets[plot.slot(512)].unwrap();
        assert_eq!((cell.low, cell.high), (1.0, 55.0));
        assert_eq!(series.buckets.len(), RESOLUTION);
        assert!(plot.render(1, 1).contains("Dense trace"));
    }

    #[test]
    fn xref_offsets_and_stream_lengths_are_valid_for_every_page() {
        let a = Chart::Length.plots("READ_LENGTH\tPAIRED_TOTAL_LENGTH_COUNT\tPAIRED_ALIGNED_LENGTH_COUNT\n150\t2000\t1984\n");
        let b = Chart::Quality.plots("QUALITY\tCOUNT_OF_Q\tCOUNT_OF_OQ\n37\t120\t40\n39\t10\t88\n");
        assert_eq!(a[0].series[0].peak, Some(Point { x: 150, y: 2000. }));
        assert_eq!(b[0].series[1].peak, Some(Point { x: 39, y: 88. }));
        let pages = [a[0].render(1, 2), b[0].render(2, 2)];
        let file = pdf("test", &pages);
        let start = file
            .split("startxref\n")
            .nth(1)
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .parse::<usize>()
            .unwrap();
        let xref = &file[start..];
        assert!(xref.starts_with("xref\n0 11\n"));
        for (index, item) in xref.lines().skip(3).take(10).enumerate() {
            let offset = item[..10].parse::<usize>().unwrap();
            assert!(file[offset..].starts_with(&format!("{} 0 obj\n", index + 1)));
        }
        for page in &pages {
            assert!(file.contains(&format!(
                "<< /Length {} >>\nstream\n{page}endstream",
                page.len()
            )));
        }
    }
}
