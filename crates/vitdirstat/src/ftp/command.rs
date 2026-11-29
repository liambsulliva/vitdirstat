//! One control line, without its CRLF, as a [`Command`].

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    User(String),
    Pass(String),
    Syst,
    Feat,
    Opts(String),
    Type(String),
    Pwd,
    Cwd(String),
    Cdup,
    Pasv,
    Epsv(Option<String>),
    List(Option<String>),
    Nlst(Option<String>),
    Retr(String),
    Stor(String),
    Size(String),
    Dele(String),
    Mkd(String),
    Rmd(String),
    Rnfr(String),
    Rnto(String),
    Abor,
    Quit,
    Noop,
    Unknown(String),
}

/// The verb is case-insensitive; the argument keeps its case.
pub(crate) fn parse(line: &str) -> Command {
    let line = line.trim_end_matches(['\r', '\n']).trim_start();
    let (verb, arg) = match line.split_once(' ') {
        Some((v, a)) => (v, a.trim()),
        None => (line, ""),
    };
    let s = |x: &str| x.to_string();
    let opt = |x: &str| (!x.is_empty()).then(|| x.to_string());
    match verb.to_ascii_uppercase().as_str() {
        "USER" => Command::User(s(arg)),
        "PASS" => Command::Pass(s(arg)),
        "SYST" => Command::Syst,
        "FEAT" => Command::Feat,
        "OPTS" => Command::Opts(s(arg)),
        "TYPE" => Command::Type(s(arg)),
        "PWD" | "XPWD" => Command::Pwd,
        "CWD" | "XCWD" => Command::Cwd(s(arg)),
        "CDUP" | "XCUP" => Command::Cdup,
        "PASV" => Command::Pasv,
        "EPSV" => Command::Epsv(opt(arg)),
        "LIST" => Command::List(opt(arg)),
        "NLST" => Command::Nlst(opt(arg)),
        "RETR" => Command::Retr(s(arg)),
        "STOR" => Command::Stor(s(arg)),
        "SIZE" => Command::Size(s(arg)),
        "DELE" => Command::Dele(s(arg)),
        "MKD" | "XMKD" => Command::Mkd(s(arg)),
        "RMD" | "XRMD" => Command::Rmd(s(arg)),
        "RNFR" => Command::Rnfr(s(arg)),
        "RNTO" => Command::Rnto(s(arg)),
        "ABOR" => Command::Abor,
        "QUIT" => Command::Quit,
        "NOOP" => Command::Noop,
        _ => Command::Unknown(verb.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbs_ignore_case_and_args_keep_it() {
        assert_eq!(parse("user anyone"), Command::User("anyone".into()));
        assert_eq!(parse("CWD /ux0:/App\r\n"), Command::Cwd("/ux0:/App".into()));
        assert_eq!(parse("RETR  spaced name.txt "), Command::Retr("spaced name.txt".into()));
        assert_eq!(parse("xpwd"), Command::Pwd);
    }

    #[test]
    fn optional_arguments() {
        assert_eq!(parse("LIST"), Command::List(None));
        assert_eq!(parse("LIST -la"), Command::List(Some("-la".into())));
        assert_eq!(parse("EPSV ALL"), Command::Epsv(Some("ALL".into())));
    }

    #[test]
    fn unknown_verb_keeps_only_the_verb() {
        // The argument might be a password typed into the wrong command.
        assert_eq!(parse("SITE CHMOD 777 x"), Command::Unknown("SITE".into()));
    }
}
