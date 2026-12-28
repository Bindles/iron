//! The mailer: Rails' `ActionMailer::Base` subclass.
//!
//! A mailer declares its envelope and the action whose template it renders.
//! The template path follows Rails: `views/<mailer>/<action>.text.erb` and
//! `views/<mailer>/<action>.html.erb`. A mailer may override either body
//! instead of using a template.

use iron::view::engine::Template;
use iron::view::{Assigns, ViewEngine};
use iron::{Error, Result};
use iron_jobs::Queue;

use crate::{DeliverLater, Mail, SmtpTransport, Transport};

/// A mailer: one message to build and, on [`Mailer::deliver`], to send.
///
/// ```ignore
/// struct Welcome { user: User }
///
/// impl iron_mail::Mailer for Welcome {
///     fn action(&self) -> &'static str { "welcome" }
///     fn from(&self) -> String { "hello@example.com".into() }
///     fn to(&self) -> Vec<String> { vec![self.user.email.clone()] }
///     fn subject(&self) -> String { "Welcome".into() }
///     fn assigns(&self) -> iron::view::Assigns {
///         let mut assigns = iron::view::Assigns::new();
///         assigns.insert("user".into(), serde_json::json!(self.user));
///         assigns
///     }
/// }
/// ```
///
/// That example is `ignore`d because `User` and the view directory are the
/// application's, not this crate's.
///
/// `Welcome` renders `views/welcome/welcome.text.erb`; `WelcomeMailer`
/// renders the same path, because the `Mailer` suffix is stripped the way
/// Rails' class name maps to a directory.
pub trait Mailer {
    /// The template's file name and the action: `welcome`.
    ///
    /// ```
    /// use iron_mail::Mailer;
    ///
    /// struct Welcome;
    /// impl Mailer for Welcome {
    ///     fn action(&self) -> &'static str { "welcome" }
    ///     fn from(&self) -> String { "hello@example.com".into() }
    ///     fn to(&self) -> Vec<String> { vec!["you@example.com".into()] }
    ///     fn subject(&self) -> String { "Welcome".into() }
    /// }
    /// assert_eq!(Welcome.action(), "welcome");
    /// ```
    fn action(&self) -> &'static str;

    /// The envelope sender, `mail(from:)`.
    ///
    /// ```
    /// use iron_mail::Mailer;
    ///
    /// struct Welcome;
    /// impl Mailer for Welcome {
    ///     fn action(&self) -> &'static str { "welcome" }
    ///     fn from(&self) -> String { "hello@example.com".into() }
    ///     fn to(&self) -> Vec<String> { vec!["you@example.com".into()] }
    ///     fn subject(&self) -> String { "Welcome".into() }
    /// }
    /// assert_eq!(Welcome.from(), "hello@example.com");
    /// ```
    fn from(&self) -> String;

    /// Every envelope recipient, `mail(to:)`. At least one is required.
    ///
    /// ```
    /// use iron_mail::Mailer;
    ///
    /// struct Welcome;
    /// impl Mailer for Welcome {
    ///     fn action(&self) -> &'static str { "welcome" }
    ///     fn from(&self) -> String { "hello@example.com".into() }
    ///     fn to(&self) -> Vec<String> { vec!["you@example.com".into()] }
    ///     fn subject(&self) -> String { "Welcome".into() }
    /// }
    /// assert_eq!(Welcome.to(), vec!["you@example.com".to_string()]);
    /// ```
    fn to(&self) -> Vec<String>;

    /// The subject, `mail(subject:)`.
    ///
    /// ```
    /// use iron_mail::Mailer;
    ///
    /// struct Welcome;
    /// impl Mailer for Welcome {
    ///     fn action(&self) -> &'static str { "welcome" }
    ///     fn from(&self) -> String { "hello@example.com".into() }
    ///     fn to(&self) -> Vec<String> { vec!["you@example.com".into()] }
    ///     fn subject(&self) -> String { "Welcome".into() }
    /// }
    /// assert_eq!(Welcome.subject(), "Welcome");
    /// ```
    fn subject(&self) -> String;

    /// The variables the template sees, as controller assigns are.
    ///
    /// ```
    /// use iron_mail::Mailer;
    /// # struct Welcome;
    /// # impl Mailer for Welcome {
    /// #     fn action(&self) -> &'static str { "welcome" }
    /// #     fn from(&self) -> String { "hello@example.com".into() }
    /// #     fn to(&self) -> Vec<String> { vec!["you@example.com".into()] }
    /// #     fn subject(&self) -> String { "Welcome".into() }
    /// # }
    /// let assigns = Welcome.assigns();
    /// assert!(assigns.is_empty());
    /// ```
    fn assigns(&self) -> Assigns {
        Assigns::new()
    }

    /// A `text/plain` body that replaces the text template.
    ///
    /// ```
    /// use iron_mail::Mailer;
    /// # struct Welcome;
    /// # impl Mailer for Welcome {
    /// #     fn action(&self) -> &'static str { "welcome" }
    /// #     fn from(&self) -> String { "hello@example.com".into() }
    /// #     fn to(&self) -> Vec<String> { vec!["you@example.com".into()] }
    /// #     fn subject(&self) -> String { "Welcome".into() }
    /// #     fn text_body(&self) -> Option<String> { Some("Hello".into()) }
    /// # }
    /// assert_eq!(Welcome.text_body().as_deref(), Some("Hello"));
    /// ```
    fn text_body(&self) -> Option<String> {
        None
    }

    /// A `text/html` body that replaces the html template.
    ///
    /// ```
    /// use iron_mail::Mailer;
    /// # struct Welcome;
    /// # impl Mailer for Welcome {
    /// #     fn action(&self) -> &'static str { "welcome" }
    /// #     fn from(&self) -> String { "hello@example.com".into() }
    /// #     fn to(&self) -> Vec<String> { vec!["you@example.com".into()] }
    /// #     fn subject(&self) -> String { "Welcome".into() }
    /// #     fn html_body(&self) -> Option<String> { Some("<p>Hello</p>".into()) }
    /// # }
    /// assert_eq!(Welcome.html_body().as_deref(), Some("<p>Hello</p>"));
    /// ```
    fn html_body(&self) -> Option<String> {
        None
    }

    /// Extra headers, as Rails' `headers` call in a mailer action sets them.
    ///
    /// `From`, `To`, `Cc`, `Bcc`, `Subject`, `Content-Type`, `MIME-Version`,
    /// `Date` and `Message-ID` are reserved for the envelope and the message;
    /// adding one is an error when the message is validated. Put every
    /// recipient in [`Mailer::to`]: a `Cc` or `Bcc` header would not add an
    /// SMTP recipient.
    ///
    /// ```
    /// use iron_mail::Mailer;
    /// # struct Welcome;
    /// # impl Mailer for Welcome {
    /// #     fn action(&self) -> &'static str { "welcome" }
    /// #     fn from(&self) -> String { "hello@example.com".into() }
    /// #     fn to(&self) -> Vec<String> { vec!["you@example.com".into()] }
    /// #     fn subject(&self) -> String { "Welcome".into() }
    /// #     fn headers(&self) -> Vec<(String, String)> {
    /// #         vec![("X-Campaign".to_string(), "welcome".to_string())]
    /// #     }
    /// # }
    /// assert_eq!(Welcome.headers()[0].0, "X-Campaign");
    /// ```
    fn headers(&self) -> Vec<(String, String)> {
        Vec::new()
    }

    /// The `Reply-To` address, if the mailer sets one.
    ///
    /// Defaults to `None`, so replies go to `from()`. Override it for a
    /// mailing list or support mailbox.
    ///
    /// ```rust
    /// use iron_mail::Mailer;
    /// # struct Welcome;
    /// # impl Mailer for Welcome {
    /// #     fn action(&self) -> &'static str { "welcome" }
    /// #     fn from(&self) -> String { "hello@example.com".into() }
    /// #     fn to(&self) -> Vec<String> { vec!["you@example.com".into()] }
    /// #     fn subject(&self) -> String { "Welcome".into() }
    /// #     fn reply_to(&self) -> Option<String> { Some("support@example.com".into()) }
    /// #     fn text_body(&self) -> Option<String> { Some("Hello".into()) }
    /// # }
    /// assert_eq!(Welcome.reply_to().as_deref(), Some("support@example.com"));
    /// ```
    fn reply_to(&self) -> Option<String> {
        None
    }

    /// The directory under `views/`, defaulting from the type name.
    ///
    /// `Welcome` and `WelcomeMailer` both give `welcome`;
    /// `Admin::WelcomeMailer` gives `welcome`, as Rails' demodulisation
    /// does.
    ///
    /// ```
    /// use iron_mail::Mailer;
    /// # struct WelcomeMailer;
    /// # impl Mailer for WelcomeMailer {
    /// #     fn action(&self) -> &'static str { "welcome" }
    /// #     fn from(&self) -> String { "hello@example.com".into() }
    /// #     fn to(&self) -> Vec<String> { vec!["you@example.com".into()] }
    /// #     fn subject(&self) -> String { "Welcome".into() }
    /// # }
    /// assert_eq!(WelcomeMailer::mailer_name(), "welcome");
    /// ```
    fn mailer_name() -> String {
        let type_name = std::any::type_name::<Self>();
        let last = iron::inflect::demodulize(type_name);
        let underscored = iron::inflect::underscore(last);
        underscored
            .strip_suffix("_mailer")
            .unwrap_or(&underscored)
            .to_string()
    }

    /// Build the message, rendering whichever templates exist.
    ///
    /// Rails' mailer renders every format that has a template, so a mailer
    /// with both `welcome.text.erb` and `welcome.html.erb` produces a
    /// `multipart/alternative` message. A missing template is an error that
    /// names both expected files; it never sends an empty body.
    ///
    /// ```
    /// use iron::view::ViewEngine;
    /// use iron_mail::Mailer;
    /// # struct Welcome;
    /// # impl Mailer for Welcome {
    /// #     fn action(&self) -> &'static str { "welcome" }
    /// #     fn from(&self) -> String { "hello@example.com".into() }
    /// #     fn to(&self) -> Vec<String> { vec!["you@example.com".into()] }
    /// #     fn subject(&self) -> String { "Welcome".into() }
    /// #     fn text_body(&self) -> Option<String> { Some("Hello".into()) }
    /// # }
    /// # fn main() -> iron::Result<()> {
    /// let views = ViewEngine::new("views", false);
    /// let mail = Welcome.mail(&views)?;
    /// assert_eq!(mail.subject(), "Welcome");
    /// # Ok(())
    /// # }
    /// ```
    fn mail(&self, views: &ViewEngine) -> Result<Mail> {
        let name = format!("{}/{}", Self::mailer_name(), self.action());
        let assigns = self.assigns();

        let mut text = self.text_body();
        if text.is_none() {
            text = render_text_template(views, &name, &assigns)?;
        }

        let html_path = views.root().join(format!("{name}.html.erb"));
        let mut html = self.html_body();
        if html.is_none() && html_path.is_file() {
            html = Some(views.render(&name, &assigns)?);
        }

        if text.is_none() && html.is_none() {
            let text_path = views.root().join(format!("{name}.text.erb"));
            return Err(Error::template(format!(
                "missing mailer template `{name}`: expected {} or {}",
                text_path.display(),
                html_path.display()
            )));
        }

        let mut mail = Mail::new(self.from(), self.to(), self.subject());
        if let Some(text) = text {
            mail = mail.with_text(text);
        }
        if let Some(html) = html {
            mail = mail.with_html(html);
        }
        if let Some(reply_to) = self.reply_to() {
            mail = mail.with_reply_to(reply_to);
        }
        for (name, value) in self.headers() {
            mail = mail.with_header(name, value);
        }
        mail.validate()?;
        Ok(mail)
    }

    /// Deliver this message through a transport: Rails' `deliver_now`.
    ///
    /// The call awaits the transport. The message keeps any attachments and
    /// encoded headers the mailer built, because this is [`Mailer::mail`]
    /// followed by [`Transport::deliver`].
    ///
    /// ```
    /// use iron::view::ViewEngine;
    /// use iron_mail::{Mailer, TestTransport};
    /// # struct Welcome;
    /// # impl Mailer for Welcome {
    /// #     fn action(&self) -> &'static str { "welcome" }
    /// #     fn from(&self) -> String { "hello@example.com".into() }
    /// #     fn to(&self) -> Vec<String> { vec!["you@example.com".into()] }
    /// #     fn subject(&self) -> String { "Welcome".into() }
    /// #     fn text_body(&self) -> Option<String> { Some("Hello".into()) }
    /// # }
    /// # #[tokio::main]
    /// # async fn main() -> iron::Result<()> {
    /// let views = ViewEngine::new("views", false);
    /// let transport = TestTransport::new();
    /// Welcome.deliver(&views, &transport).await?;
    /// assert_eq!(transport.len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    async fn deliver<T: Transport + ?Sized>(
        &self,
        views: &ViewEngine,
        transport: &T,
    ) -> Result<()> {
        let mail = self.mail(views)?;
        transport.deliver(&mail).await
    }

    /// Render the message now and enqueue it: Rails' `deliver_later`.
    ///
    /// The message is built before the job is enqueued, so a missing
    /// template or a header the envelope owns is an error at the call site,
    /// not a failure in a worker. `queue` is an [`iron_jobs::Queue`]; the job
    /// runs on the `"mail"` queue and sends through `transport` when a
    /// worker performs it. It has no retries, because an SMTP failure is
    /// ambiguous and a retry can double-send.
    ///
    /// Only [`SmtpTransport`] is accepted: it is the transport a background
    /// send can own, while a capturing transport belongs to the test that
    /// holds it. The job is not serialisable, so it travels through an
    /// in-process queue; a persistent adapter reports that it cannot store
    /// it.
    ///
    /// ```
    /// use iron::view::ViewEngine;
    /// use iron_mail::{Mailer, SmtpTransport};
    /// # struct Welcome;
    /// # impl Mailer for Welcome {
    /// #     fn action(&self) -> &'static str { "welcome" }
    /// #     fn from(&self) -> String { "hello@example.com".into() }
    /// #     fn to(&self) -> Vec<String> { vec!["you@example.com".into()] }
    /// #     fn subject(&self) -> String { "Welcome".into() }
    /// #     fn text_body(&self) -> Option<String> { Some("Hello".into()) }
    /// # }
    /// # fn main() -> iron::Result<()> {
    /// let views = ViewEngine::new("views", false);
    /// let queue = iron_jobs::Queue::new(iron_jobs::MemoryAdapter::new());
    /// let transport = SmtpTransport::new("127.0.0.1:2525");
    /// Welcome.deliver_later(&views, &queue, &transport)?;
    /// assert_eq!(queue.len("mail"), 1);
    /// # Ok(())
    /// # }
    /// ```
    fn deliver_later(
        &self,
        views: &ViewEngine,
        queue: &Queue,
        transport: &SmtpTransport,
    ) -> Result<()> {
        let mail = self.mail(views)?;
        queue.enqueue(DeliverLater::new(mail, transport.clone()))
    }
}

/// Render `views/<name>.text.erb`, or `None` when the file does not exist.
///
/// `ViewEngine` looks for `.html.erb`, `.erb` and `.html`, so the text
/// template is loaded here and rendered with the engine's loader: a partial
/// inside a mailer template still resolves relative to the template.
fn render_text_template(
    views: &ViewEngine,
    name: &str,
    assigns: &Assigns,
) -> Result<Option<String>> {
    let path = views.root().join(format!("{name}.text.erb"));
    if !path.is_file() {
        return Ok(None);
    }
    let source = std::fs::read_to_string(&path)
        .map_err(|err| Error::template(format!("could not read {}: {err}", path.display())))?;
    let template = Template::parse(&source, name)?;
    template.render(assigns, None, views).map(Some)
}
