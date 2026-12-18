//! The Qt command line helpers some commands use for their arguments:
//! `QProcess::splitCommand` and the parts of `QCommandLineParser` they
//! rely on (`ParseAsLongOptions`, options with values).

/// `QProcess::splitCommand`: splits on whitespace; double quotes group
/// words, and three quotes in a row make one literal quote.
pub fn split_command(command: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut tmp = String::new();
    let mut quote_count = 0;
    let mut in_quote = false;
    for c in command.chars() {
        if c == '"' {
            quote_count += 1;
            if quote_count == 3 {
                // Third consecutive quote.
                quote_count = 0;
                tmp.push(c);
            }
            continue;
        }
        if quote_count > 0 {
            if quote_count == 1 {
                in_quote = !in_quote;
            }
            quote_count = 0;
        }
        if !in_quote && c.is_whitespace() {
            if !tmp.is_empty() {
                args.push(std::mem::take(&mut tmp));
            }
        } else {
            tmp.push(c);
        }
    }
    if !tmp.is_empty() {
        args.push(tmp);
    }
    args
}

/// What to do with options after the first positional argument
/// (`QCommandLineParser::OptionsAfterPositionalArgumentsMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterPositional {
    ParseAsOptions,
    ParseAsPositionalArguments,
}

/// A parsed command line: the values of each option given to
/// [`parse`], by index, and the positional arguments.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Parsed {
    /// `isSet`: whether each option appeared (even without its value).
    set: Vec<bool>,
    values: Vec<Vec<String>>,
    pub positionals: Vec<String>,
}

impl Parsed {
    pub fn is_set(&self, option: usize) -> bool {
        self.set.get(option).copied().unwrap_or(false)
    }

    /// `QCommandLineParser::value`: the last value, or empty.
    pub fn value(&self, option: usize) -> &str {
        self.values
            .get(option)
            .and_then(|v| v.last())
            .map_or("", String::as_str)
    }

    /// `QCommandLineParser::values`.
    pub fn values(&self, option: usize) -> &[String] {
        self.values.get(option).map_or(&[], Vec::as_slice)
    }
}

/// `QCommandLineParser::parse` with `ParseAsLongOptions` (`-title` is the
/// long option `title`): `args[0]` is the program name. Each entry of
/// `options` lists one option's names; every option takes a value
/// (`--name value` or `--name=value`). Unknown options are dropped; an
/// option missing its value at the end counts as set with no value.
pub fn parse(args: &[String], options: &[&[&str]], mode: AfterPositional) -> Parsed {
    let mut parsed = Parsed {
        set: vec![false; options.len()],
        values: vec![Vec::new(); options.len()],
        positionals: Vec::new(),
    };
    let find = |name: &str| options.iter().position(|names| names.contains(&name));
    let mut iter = args.iter().skip(1);
    // Set by the first positional other than a lone `-`, which Qt treats as
    // a positional without ending option parsing.
    let mut force_positional = false;
    while let Some(arg) = iter.next() {
        if force_positional {
            parsed.positionals.push(arg.clone());
            continue;
        }
        if arg == "--" {
            parsed.positionals.extend(iter.by_ref().cloned());
            break;
        }
        let option = arg
            .strip_prefix("--")
            .or_else(|| arg.strip_prefix('-'))
            .filter(|o| !o.is_empty());
        let Some(option) = option else {
            if arg != "-" && mode == AfterPositional::ParseAsPositionalArguments {
                force_positional = true;
            }
            parsed.positionals.push(arg.clone());
            continue;
        };
        let (name, inline) = match option.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (option, None),
        };
        let Some(index) = find(name) else {
            continue;
        };
        parsed.set[index] = true;
        if let Some(value) = inline.or_else(|| iter.next().cloned()) {
            parsed.values[index].push(value);
        }
    }
    parsed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_like_qprocess() {
        assert_eq!(
            split_command(r#"/poll --title "Best game?" -c "A B"  -c C"#),
            ["/poll", "--title", "Best game?", "-c", "A B", "-c", "C"]
        );
        assert_eq!(split_command(r#"say """hi""""#), ["say", "\"hi\""]);
        assert_eq!(split_command(r#"a"b c"d"#), ["ab cd"]);
        assert!(split_command("   ").is_empty());
    }

    #[test]
    fn parses_long_options_with_values() {
        let args = split_command(r#"/poll -title "T" --duration=30 x --choice a -c b --nope"#);
        let p = parse(
            &args,
            &[&["t", "title"], &["d", "duration"], &["c", "choice"]],
            AfterPositional::ParseAsOptions,
        );
        assert_eq!(p.value(0), "T");
        assert_eq!(p.value(1), "30");
        assert_eq!(p.values(2), ["a", "b"]);
        assert_eq!(p.positionals, ["x"]);

        let args = split_command("/x --title");
        let p = parse(&args, &[&["title"]], AfterPositional::ParseAsOptions);
        assert!(p.is_set(0));
        assert_eq!(p.value(0), "");
    }

    #[test]
    fn options_after_positionals_can_be_positional() {
        let args = split_command("/clip my title -d 30");
        let p = parse(
            &args,
            &[&["d", "duration"]],
            AfterPositional::ParseAsPositionalArguments,
        );
        assert!(!p.is_set(0));
        assert_eq!(p.positionals, ["my", "title", "-d", "30"]);

        let args = split_command("/clip - -d 30");
        let p = parse(
            &args,
            &[&["d", "duration"]],
            AfterPositional::ParseAsPositionalArguments,
        );
        assert_eq!(
            p.value(0),
            "30",
            "a lone - is positional but keeps options going"
        );
        assert_eq!(p.positionals, ["-"]);
    }
}
