// SPDX-License-Identifier: BSD-2-Clause
use crate::{
    config::{Config, Mode, Ordering},
    elf::number,
};
use std::collections::BTreeMap;

pub struct Options {
    pub config: Config,
    pub elf: String,
    pub manifest: String,
    pub cpuid: String,
    pub timeout_ms: u64,
    pub block_limit: u64,
}

fn switch(value: &str) -> Result<bool, String> {
    match value {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err("switch must be on or off".into()),
    }
}

impl Options {
    pub fn parse(input: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut args = BTreeMap::new();
        let mut input = input.into_iter();
        while let Some(key) = input.next() {
            let value = input.next().ok_or("options require values")?;
            if ![
                "--elf",
                "--manifest",
                "--cpuid",
                "--mode",
                "--count",
                "--observer",
                "--timing",
                "--ordering",
                "--timeout-ms",
                "--block-limit",
            ]
            .contains(&key.as_str())
                || args.insert(key, value).is_some()
            {
                return Err("unknown/duplicate option".into());
            }
        }
        let get = |key: &str| {
            args.get(key)
                .map(String::as_str)
                .ok_or_else(|| format!("missing {key}"))
        };
        let config = Config {
            mode: Mode::parse(get("--mode")?)?,
            count: switch(get("--count")?)?,
            observer: switch(get("--observer")?)?,
            primary: match get("--timing")? {
                "primary" => true,
                "diagnostic" => false,
                _ => return Err("timing must be primary or diagnostic".into()),
            },
            ordering: match get("--ordering")? {
                "full-tso" => Ordering::FullTso,
                "entso-verified" => Ordering::EntsoVerified,
                _ => return Err("invalid ordering".into()),
            },
        };
        config.plan()?;
        let timeout_ms = number(get("--timeout-ms")?)?;
        let block_limit = number(get("--block-limit")?)?;
        if !(1..=300_000).contains(&timeout_ms) || block_limit == 0 {
            return Err("invalid timeout/block limit".into());
        }
        Ok(Self {
            config,
            elf: get("--elf")?.into(),
            manifest: get("--manifest")?.into(),
            cpuid: get("--cpuid")?.into(),
            timeout_ms,
            block_limit,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const VALID: &str="--elf own.elf --manifest own.plan --cpuid oracle.cpuid --mode E0 --count off --observer off --timing primary --ordering full-tso --timeout-ms 60000 --block-limit 100000000";
    fn parse(s: &str) -> Result<Options, String> {
        Options::parse(s.split_whitespace().map(str::to_owned))
    }
    #[test]
    fn explicit_cli_has_no_implicit_defaults() {
        assert_eq!(parse(VALID).unwrap().config.mode, Mode::E0);
        let words: Vec<_> = VALID.split_whitespace().collect();
        for omit in 0..10 {
            let mut args = words.clone();
            args.drain(2 * omit..2 * omit + 2);
            assert!(Options::parse(args.into_iter().map(str::to_owned)).is_err());
        }
        for extra in [" --unknown 1", " --mode E0", " --count", " --observer auto"] {
            assert!(parse(&(VALID.to_string() + extra)).is_err());
        }
    }
    #[test]
    fn rejects_invalid_cells_before_engine_creation() {
        for (from, to) in [
            ("E0", "e0"),
            ("count off", "count on"),
            ("observer off", "observer on"),
            ("primary", "auto"),
            ("full-tso", "host"),
            ("60000", "0"),
            ("60000", "300001"),
            ("100000000", "0"),
        ] {
            assert!(parse(&VALID.replace(from, to)).is_err(), "{to}");
        }
        let diagnostic = VALID
            .replace("primary", "diagnostic")
            .replace("count off", "count on")
            .replace("observer off", "observer on")
            .replace("E0", "R");
        assert_eq!(
            parse(&diagnostic).unwrap().config.plan().unwrap().threshold,
            Some(50)
        );
    }
}
