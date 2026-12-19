//! A strict `--flag value` / `--flag=value` parser for the newer subcommands.
//!
//! Unknown flags, repeated flags, stray positional arguments and a value flag with no value
//! are all errors, so a typo fails closed instead of being silently ignored.

pub struct Flags {
    values: Vec<(&'static str, String)>,
    switches: Vec<&'static str>,
}

impl Flags {
    /// Parses `args` against the flags a command accepts. `value_flags` take one value each;
    /// `switch_flags` take none.
    pub fn parse(
        args: &[String],
        value_flags: &[&'static str],
        switch_flags: &[&'static str],
    ) -> Result<Self, String> {
        let mut flags = Self {
            values: Vec::new(),
            switches: Vec::new(),
        };
        let mut index = 0;
        while index < args.len() {
            let arg = args[index].as_str();
            let (name, inline) = match arg.split_once('=') {
                Some((name, value)) if name.starts_with("--") => (name, Some(value.to_string())),
                _ => (arg, None),
            };
            if let Some(&flag) = value_flags.iter().find(|flag| **flag == name) {
                let value = match inline {
                    Some(value) => value,
                    None => {
                        index += 1;
                        args.get(index)
                            .cloned()
                            .ok_or_else(|| format!("{flag} requires a value"))?
                    }
                };
                if flags.get(flag).is_some() {
                    return Err(format!("{flag} given more than once"));
                }
                flags.values.push((flag, value));
            } else if let Some(&flag) = switch_flags.iter().find(|flag| **flag == arg) {
                if flags.has(flag) {
                    return Err(format!("{flag} given more than once"));
                }
                flags.switches.push(flag);
            } else if arg.starts_with('-') && arg.len() > 1 {
                return Err(format!("unknown flag {name}"));
            } else {
                return Err(format!("unexpected argument {arg:?}"));
            }
            index += 1;
        }
        Ok(flags)
    }

    pub fn get(&self, flag: &str) -> Option<&str> {
        self.values
            .iter()
            .find(|(name, _)| *name == flag)
            .map(|(_, value)| value.as_str())
    }

    pub fn required(&self, flag: &str) -> Result<&str, String> {
        self.get(flag).ok_or_else(|| format!("missing {flag}"))
    }

    pub fn has(&self, flag: &str) -> bool {
        self.switches.contains(&flag)
    }
}
