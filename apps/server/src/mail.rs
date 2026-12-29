//! Correos con los códigos, en el idioma de la aplicación.
use lettre::message::Mailbox;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

pub enum Mail {
    Smtp(Box<AsyncSmtpTransport<Tokio1Executor>>, Mailbox),
    Console,
    #[cfg(test)]
    Kept(std::sync::Mutex<Vec<(String, String)>>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind { Confirm, Reset, /** Alguien intenta crear una cuenta con un correo que ya tiene una. */ Exists }

fn text(kind: Kind, lang: &str, code: &str) -> (String, String) {
    let (subject, before, after) = match (kind, lang) {
        (Kind::Exists, l) if l.starts_with("es") => ("Ya tienes cuenta en Lumbra", "Alguien ha intentado crear una cuenta de Lumbra con este correo, pero ya tienes una. Entra con tu contraseña o pulsa \"He olvidado la contraseña\".", ""),
        (Kind::Exists, "pt") => ("Já tem conta no Lumbra", "Alguém tentou criar uma conta do Lumbra com este e-mail, mas já existe uma. Entre com a sua senha ou recupere-a.", ""),
        (Kind::Exists, "fr") => ("Vous avez déjà un compte Lumbra", "Quelqu'un a essayé de créer un compte Lumbra avec cette adresse, mais vous en avez déjà un. Connectez-vous ou réinitialisez votre mot de passe.", ""),
        (Kind::Exists, "it") => ("Hai già un account Lumbra", "Qualcuno ha provato a creare un account Lumbra con questo indirizzo, ma ne hai già uno. Accedi o recupera la password.", ""),
        (Kind::Exists, "de") => ("Du hast bereits ein Lumbra-Konto", "Jemand wollte mit dieser Adresse ein Lumbra-Konto erstellen, du hast aber schon eines. Melde dich an oder setze dein Passwort zurück.", ""),
        (Kind::Exists, _) => ("You already have a Lumbra account", "Someone tried to create a Lumbra account with this address, but you already have one. Sign in or reset your password.", ""),
        (_, l) if l.starts_with("es") => ("Tu código de Lumbra", "Tu código de Lumbra es:", "Caduca en 15 minutos. Si no lo has pedido tú, ignora este correo."),
        (_, "pt") => ("O seu código do Lumbra", "O seu código do Lumbra é:", "Expira em 15 minutos. Se não o pediu, ignore este e-mail."),
        (_, "fr") => ("Votre code Lumbra", "Votre code Lumbra est :", "Il expire dans 15 minutes. Si vous ne l'avez pas demandé, ignorez cet e-mail."),
        (_, "it") => ("Il tuo codice Lumbra", "Il tuo codice Lumbra è:", "Scade tra 15 minuti. Se non l'hai chiesto tu, ignora questa email."),
        (_, "de") => ("Dein Lumbra-Code", "Dein Lumbra-Code lautet:", "Er läuft in 15 Minuten ab. Wenn du ihn nicht angefordert hast, ignoriere diese E-Mail."),
        _ => ("Your Lumbra code", "Your Lumbra code is:", "It expires in 15 minutes. If you did not ask for it, ignore this email."),
    };
    (subject.into(), if kind == Kind::Exists { before.into() } else { format!("{before}\n\n    {code}\n\n{after}\n") })
}

impl Mail {
    pub fn new(url: &str, from: &str) -> Result<Self, String> {
        if url == "consola" { return Ok(Self::Console) }
        if !url.starts_with("smtps://") && !url.contains("tls=required") { return Err("LUMBRA_SMTP tiene que ir cifrado (smtps://)".into()) }
        // El error podría repetir la dirección, que lleva la clave.
        let smtp = AsyncSmtpTransport::<Tokio1Executor>::from_url(url).map_err(|_| "LUMBRA_SMTP no es válida")?.build();
        Ok(Self::Smtp(Box::new(smtp), from.parse().map_err(|_| "LUMBRA_REMITE no es válido")?))
    }
    /// Lo manda sin hacer esperar: si tardase distinto, se sabría qué correos tienen cuenta.
    pub async fn send(&self, to: &str, kind: Kind, lang: &str, code: &str) {
        let (subject, body) = text(kind, lang, code);
        match self {
            Self::Smtp(smtp, from) => {
                let Ok(to) = to.parse::<Mailbox>() else { return };
                let Ok(m) = Message::builder().from(from.clone()).to(to).subject(subject).body(body) else { return };
                if let Err(e) = smtp.send(m).await { eprintln!("correo: {e}") }
            }
            Self::Console => println!("[{to}] {subject}: {code}"),
            #[cfg(test)]
            Self::Kept(all) => all.lock().unwrap().push((to.into(), if kind == Kind::Exists { "existe".into() } else { code.into() })),
        }
    }
}
