//! Column widths for tables, shared by the Word and PDF writers so that a table
//! takes the same proportions in both. A column is never narrower than its
//! longest word, so words are not broken, and it asks for the room its longest
//! cell would take, up to a cap, so that one long paragraph does not take the
//! table. Spare room goes to the columns that want the most.

use super::model as m;

/// Padding a cell keeps on each side, in characters (about 6 pt either side).
const PAD: f32 = 2.0;
/// Fewest characters a column is given for its longest word.
const MIN_WORD: f32 = 3.0;
/// Most characters a column asks for: longer text wraps inside the column.
const WANT_CAP: f32 = 40.0;
/// Average advance of a character, as a fraction of the font size. Digits and capitals are
/// wider than the average, so the estimate is generous: ids such as `D-01` then keep whole.
const CHAR_EM: f32 = 0.6;

/// The width of each of `columns` columns, which add up to `total`. `rows` are
/// every row of the table, the header first when there is one; `total` and `em`
/// (the font size) are in the same unit, and the widths come back in that unit.
pub fn column_widths<'a>(
    rows: impl Iterator<Item = &'a [m::Inlines]>,
    columns: usize,
    total: f32,
    em: f32,
) -> Vec<f32> {
    let mut word = vec![0usize; columns];
    let mut text = vec![0usize; columns];
    for row in rows {
        for (index, cell) in row.iter().enumerate().take(columns) {
            let plain = m::plain_text(cell);
            text[index] = text[index].max(plain.chars().count());
            for piece in plain.split_whitespace() {
                word[index] = word[index].max(piece.chars().count());
            }
        }
    }

    let char_width = em * CHAR_EM;
    let room = total / char_width;
    let low: Vec<f32> = word
        .iter()
        .map(|longest| (*longest as f32).max(MIN_WORD) + PAD)
        .collect();
    let high: Vec<f32> = text
        .iter()
        .zip(&low)
        .map(|(longest, least)| ((*longest as f32).min(WANT_CAP) + PAD).max(*least))
        .collect();
    let low_sum: f32 = low.iter().sum();
    let high_sum: f32 = high.iter().sum();

    let widths: Vec<f32> = if high_sum <= room {
        // Everything fits as wanted: the spare room goes in proportion to the wants.
        high.iter().map(|want| want * room / high_sum).collect()
    } else if low_sum <= room {
        // Not everything fits: each column grows from its longest word toward its
        // want, at the same pace, until the table is full.
        let pace = (room - low_sum) / (high_sum - low_sum);
        low.iter()
            .zip(&high)
            .map(|(least, want)| least + (want - least) * pace)
            .collect()
    } else {
        // Even the longest words do not fit, so their lines break inside them.
        low.iter().map(|least| least * room / low_sum).collect()
    };
    widths.into_iter().map(|width| width * char_width).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(text: &str) -> m::Inlines {
        vec![m::Span::plain(text)]
    }

    fn widths(rows: &[Vec<m::Inlines>], columns: usize, total: f32) -> Vec<f32> {
        column_widths(rows.iter().map(Vec::as_slice), columns, total, 10.0)
    }

    #[test]
    fn widths_add_up_to_the_table_width() {
        let rows = vec![
            vec![cell("No"), cell("Tindakan"), cell("Tenggat")],
            vec![
                cell("A-01"),
                cell("Lengkapi kategori proses custom list, termasuk procure to pay"),
                cell("Tidak dinyatakan"),
            ],
        ];
        let total = 451.0;
        let sum: f32 = widths(&rows, 3, total).iter().sum();
        assert!((sum - total).abs() < 0.01, "{sum} != {total}");
    }

    #[test]
    fn a_column_is_never_narrower_than_its_longest_word() {
        let rows = vec![
            vec![cell("No"), cell("Topik terkait")],
            vec![cell("A-01"), cell("Materi pelatihan")],
            vec![
                cell("A-02"),
                cell("Kelengkapan data untuk evaluasi setelah rapat"),
            ],
        ];
        let char_width = 10.0 * CHAR_EM;
        let widths = widths(&rows, 2, 120.0);
        let longest_word = "Kelengkapan".chars().count() as f32;
        assert!(widths[1] >= (longest_word + PAD) * char_width - 0.01);
        assert!(widths[0] >= ("A-01".chars().count() as f32 + PAD) * char_width - 0.01);
    }

    #[test]
    fn long_text_takes_more_room_than_a_short_column() {
        let rows = vec![
            vec![cell("No"), cell("Keputusan")],
            vec![
                cell("D-01"),
                cell("Gunakan dua agen secara berurutan dengan spesifikasi"),
            ],
        ];
        let widths = widths(&rows, 2, 451.0);
        assert!(widths[1] > 3.0 * widths[0]);
    }
}
