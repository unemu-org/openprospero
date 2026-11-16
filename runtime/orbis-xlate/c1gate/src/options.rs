// SPDX-License-Identifier: BSD-2-Clause
use crate::config::{Config, Mode, Ordering};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Environment {
    Hvf,
    Tcg,
}

impl Environment {
    pub fn name(self) -> &'static str {
        match self {
            Self::Hvf => "hvf",
            Self::Tcg => "tcg",
        }
    }
}

pub struct Options {
    pub config: Config,
    pub environment: Environment,
    pub iterations: u64,
    pub control_first: bool,
    pub fp_on_first: bool,
}

impl Options {
    pub fn parse(input: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut args = BTreeMap::new();
        let mut input = input.into_iter();
        while let Some(key) = input.next() {
            let value = input.next().ok_or("every option requires a value")?;
            if ![
                "--iterations",
                "--environment",
                "--boundary",
                "--pair-order",
                "--fp-order",
                "--mode",
                "--count",
                "--observer",
                "--timing",
                "--ordering",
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
        if get("--boundary")? != "publication-native-proxy" {
            return Err(
                "only publication-native-proxy is implemented; real XI requires later integration"
                    .into(),
            );
        }
        let config = Config {
            mode: Mode::parse(get("--mode")?)?,
            count: match get("--count")? {
                "off" => false,
                "on" => true,
                _ => return Err("invalid count".into()),
            },
            observer: match get("--observer")? {
                "off" => false,
                "on" => true,
                _ => return Err("invalid observer".into()),
            },
            primary: match get("--timing")? {
                "primary" => true,
                "diagnostic" => false,
                _ => return Err("invalid timing".into()),
            },
            ordering: match get("--ordering")? {
                "full-tso" => Ordering::FullTso,
                "entso-verified" => Ordering::EntsoVerified,
                _ => return Err("invalid ordering".into()),
            },
        };
        config.plan()?;
        if config.mode != Mode::E0 || config.count || config.observer {
            return Err(
                "gate has no translated execution: require E0, count off, observer off".into(),
            );
        }
        let environment = match get("--environment")? {
            "hvf" => Environment::Hvf,
            "tcg" => Environment::Tcg,
            _ => return Err("environment must be hvf or tcg".into()),
        };
        if config.ordering == Ordering::EntsoVerified && environment != Environment::Hvf {
            return Err("EnTSO attestation requires the HVF leg".into());
        }
        let iterations: u64 = get("--iterations")?
            .parse()
            .map_err(|_| "invalid iterations")?;
        if !(1..=100_000_000).contains(&iterations) {
            return Err("iterations must be 1..100000000; pilot at 100000".into());
        }
        Ok(Self {
            config,
            environment,
            iterations,
            control_first: match get("--pair-order")? {
                "control-ops" => true,
                "ops-control" => false,
                _ => return Err("invalid pair-order".into()),
            },
            fp_on_first: match get("--fp-order")? {
                "on-off" => true,
                "off-on" => false,
                _ => return Err("invalid fp-order".into()),
            },
        })
    }

    /// External environment assertion, checked against the artifact target.
    pub fn validate_target(&self, os: &str, arch: &str) -> Result<(), &'static str> {
        if os != "freebsd"
            || !matches!(
                (self.environment, arch),
                (Environment::Hvf, "aarch64") | (Environment::Tcg, "x86_64")
            )
        {
            return Err("require native FreeBSD aarch64/HVF or x86_64/TCG artifact");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const VALID: &str = "--iterations 100000 --environment hvf --boundary publication-native-proxy --pair-order control-ops --fp-order off-on --mode E0 --count off --observer off --timing primary --ordering entso-verified";
    fn parse(s: &str) -> Result<Options, String> {
        Options::parse(s.split_whitespace().map(str::to_owned))
    }
    #[test]
    fn requires_explicit_complete_cell() {
        let words: Vec<_> = VALID.split_whitespace().collect();
        for omit in 0..10 {
            let mut args = words.clone();
            args.drain(omit * 2..omit * 2 + 2);
            assert!(Options::parse(args.into_iter().map(str::to_owned)).is_err());
        }
        for extra in [" --mode E0", " --unknown x", " --count"] {
            assert!(parse(&(VALID.to_owned() + extra)).is_err());
        }
        let options = parse(VALID).unwrap();
        assert_eq!(options.iterations, 100_000);
        assert!(options.control_first && !options.fp_on_first);
    }
    #[test]
    fn rejects_mislabelled_or_unimplemented_measurements() {
        for (from, to) in [
            ("publication-native-proxy", "arm64-XI"),
            ("publication-native-proxy", "real-xi"),
            ("E0", "R"),
            ("count off", "count on"),
            ("observer off", "observer on"),
            ("100000", "0"),
            ("100000", "100000001"),
            ("100000", "-1"),
            ("hvf", "tcg"),
            ("off-on", "auto"),
            ("control-ops", "auto"),
            ("primary", "auto"),
        ] {
            assert!(parse(&VALID.replace(from, to)).is_err(), "{to}");
        }
        let hvf = parse(VALID).unwrap();
        assert!(hvf.validate_target("freebsd", "aarch64").is_ok());
        for (os, arch) in [
            ("macos", "aarch64"),
            ("linux", "x86_64"),
            ("freebsd", "x86_64"),
        ] {
            assert!(hvf.validate_target(os, arch).is_err());
        }
        let tcg = parse(
            &VALID
                .replace("hvf", "tcg")
                .replace("entso-verified", "full-tso"),
        )
        .unwrap();
        assert!(tcg.validate_target("freebsd", "x86_64").is_ok());
        assert!(tcg.validate_target("freebsd", "aarch64").is_err());
    }
}
