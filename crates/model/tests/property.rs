use std::collections::BTreeSet;

use std::fmt::Write as _;

use proptest::collection::vec;
use proptest::prelude::*;
use ranki_model::cloze::MAX_CLOZE_ORDINAL;
use ranki_model::cloze::cloze_markers;
use ranki_model::cloze::cloze_ordinals;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    /// Cloze numbers map to card ordinals with `c0` ignored and the rest
    /// capped, whatever markers a field carries (5482c826 template alignment).
    #[test]
    fn cloze_ordinals_match_the_generated_numbers(
        fields in vec(
            vec(
                (0u32..1000, "[a-z ]{1,6}"),
                0..4,
            ).prop_map(|markers| {
                let mut text = String::from("pre ");
                let mut numbers = Vec::new();
                for (number, body) in &markers {
                    numbers.push(*number);
                    let _ = write!(text, "{{{{c{number}::{body}}}}} post ");
                }
                (text, numbers)
            }),
            0..4,
        )
    ) {
        let texts: Vec<String> = fields.iter().map(|(text, _)| text.clone()).collect();
        let mut expected = BTreeSet::new();
        for (_, numbers) in &fields {
            for number in numbers {
                if *number > 0 {
                    let capped = number.saturating_sub(1).min(u32::from(MAX_CLOZE_ORDINAL));
                    let _ = expected.insert(u16::try_from(capped).unwrap());
                }
            }
        }
        prop_assert_eq!(cloze_ordinals(&texts), expected);
        for (text, numbers) in &fields {
            let found: Vec<u32> = cloze_markers(text)
                .iter()
                .flat_map(|marker| marker.numbers.iter().copied())
                .collect();
            prop_assert_eq!(found, numbers.clone(), "field {}", text);
        }
    }

}
