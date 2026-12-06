use super::*;

#[test]
fn streaming_blank_scans_match_line_vector_reference() {
    // Exercise complete and partial lines, quote prefixes, tabs, Unicode and
    // empty seams. The reference deliberately uses the previous full scan.
    let parts = ["", " ", "\t", "> > ", "text", "€🙂", "\u{2003}"];
    for a in parts {
        for b in parts {
            for c in parts {
                for suffix in ["", "\n"] {
                    let region = format!("{a}\n{b}\n{c}{suffix}");
                    check_region(&region);
                }
            }
        }
        check_region(a);
    }
}

fn check_region(region: &str) {
    for prefix in ["abc", "ab\n"] {
        let source = format!("{prefix}{region}suffix");
        let range = prefix.len()..prefix.len() + region.len();
        let mut complete: Vec<_> = region.split('\n').collect();
        complete.pop();
        for alert in [false, true] {
            let expected = complete
                .iter()
                .skip(usize::from(alert))
                .take_while(|line| blank_in_container(line))
                .count();
            assert_eq!(leading_blanks(&source, range.clone(), alert), expected);
        }
        for terminated in [false, true] {
            let mut gap = complete.clone();
            if !terminated && gap.first() == Some(&"") {
                gap.remove(0);
            }
            let expected = gap
                .iter()
                .take_while(|line| blank_in_container(line))
                .count();
            assert_eq!(gap_blanks(&source, range.clone(), terminated), expected);
            let mut tail: Vec<_> = region.split('\n').collect();
            if region.ends_with('\n') {
                tail.pop();
            }
            if !terminated && tail.first() == Some(&"") {
                tail.remove(0);
            }
            let expected = if region.is_empty() {
                0
            } else {
                tail.iter()
                    .rev()
                    .take_while(|line| blank_in_container(line))
                    .count()
            };
            assert_eq!(
                trailing_blanks(&source, range.clone(), terminated),
                expected
            );
        }
        let mut at = range.start;
        let mut expected_end = at;
        for line in region.split('\n') {
            if !blank_in_container(line) {
                expected_end = at + line.len();
            }
            at += line.len() + 1;
        }
        assert_eq!(last_content_end(&source, &range), expected_end);
        let region = &source[expected_end..range.end];
        let mut tail: Vec<_> = region.split('\n').collect();
        if region.is_empty() || region.ends_with('\n') {
            tail.pop();
        }
        if !ends_with_newline(&source, expected_end) && tail.first() == Some(&"") {
            tail.remove(0);
        }
        assert_eq!(
            item_blank_lines(&source, expected_end, range.end).collect::<Vec<_>>(),
            tail
        );
        for indent in 0..=5 {
            let expected = tail
                .iter()
                .rev()
                .take_while(|line| blank_line_width(line).is_some_and(|width| width >= indent))
                .count();
            assert_eq!(
                item_trailing_blanks(&source, range.clone(), indent, expected_end),
                expected
            );
            let expected_claimed = tail
                .iter()
                .rev()
                .skip_while(|line| blank_line_width(line) == Some(0))
                .take_while(|line| blank_line_width(line).is_some_and(|width| width >= indent))
                .count();
            assert_eq!(
                item_claimed_trailing_blanks(&source, range.clone(), indent),
                expected_claimed
            );
        }
    }
}
