//! What went wrong in a stretch of the event log, for someone looking for a bug: the errors the
//! page printed or threw, the requests that did not get a good answer, and what the engine could
//! not do for it. It is read out of the log, so it says nothing the log does not.

use serde::Serialize;

use crate::Event;

/// The most kept of each kind, so a page in a loop cannot make the answer huge.
const MAX_EACH: usize = 30;

/// One line the console showed, and how often.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Said {
    pub text: String,
    pub times: u32,
}

/// One request that did not end well, and how often.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Broken {
    /// Not known for a request that was refused before it was made.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    pub url: String,
    /// The server's answer, when it gave one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    /// Why there was no answer, when there was none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub times: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Problems {
    /// `console.error`, and errors nothing caught.
    pub errors: Vec<Said>,
    pub warnings: Vec<Said>,
    /// What the page asked for that this engine does not do. Such a fault may not be the app's.
    pub unsupported: Vec<Said>,
    /// Answers of 400 and above, requests that got none, and requests that were refused.
    pub requests: Vec<Broken>,
    /// How many more were seen after a list was full, repeats counted.
    pub left_out: usize,
}

impl Problems {
    pub fn read(events: &[Event]) -> Self {
        let mut found = Self::default();
        let mut method = None;
        for event in events {
            match event {
                Event::Request { method: m, url } => method = Some((m.clone(), url.clone())),
                Event::Response { url, status } if *status >= 400 => {
                    let method = method
                        .as_ref()
                        .filter(|(_, asked)| asked == url)
                        .map(|(m, _)| m.clone());
                    found.request(method, url, Some(*status), None);
                }
                Event::Failed {
                    method,
                    url,
                    reason,
                } => found.request(Some(method.clone()), url, None, Some(reason.clone())),
                Event::Refused { url, code } => {
                    found.request(None, url, None, Some(format!("refused: {code}")));
                }
                Event::Console { level, text } => {
                    let list = match level.as_str() {
                        "error" => &mut found.errors,
                        "warn" => &mut found.warnings,
                        "unsupported" => &mut found.unsupported,
                        _ => continue,
                    };
                    if let Some(said) = list.iter_mut().find(|s| s.text == *text) {
                        said.times += 1;
                    } else if list.len() < MAX_EACH {
                        list.push(Said {
                            text: text.clone(),
                            times: 1,
                        });
                    } else {
                        found.left_out += 1;
                    }
                }
                _ => {}
            }
        }
        found
    }

    /// Nothing an app should be blamed for: no errors and no broken requests.
    pub fn is_clean(&self) -> bool {
        self.errors.is_empty() && self.requests.is_empty()
    }

    fn request(
        &mut self,
        method: Option<String>,
        url: &str,
        status: Option<u16>,
        error: Option<String>,
    ) {
        let same = self
            .requests
            .iter_mut()
            .find(|b| b.url == url && b.method == method && b.status == status && b.error == error);
        if let Some(broken) = same {
            broken.times += 1;
        } else if self.requests.len() < MAX_EACH {
            self.requests.push(Broken {
                method,
                url: url.to_owned(),
                status,
                error,
                times: 1,
            });
        } else {
            self.left_out += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn console(level: &str, text: &str) -> Event {
        Event::Console {
            level: level.into(),
            text: text.into(),
        }
    }

    #[test]
    fn errors_and_broken_requests_are_kept_and_the_rest_is_not() {
        let url = "http://example.test/api";
        let events = [
            Event::Request {
                method: "GET".into(),
                url: url.into(),
            },
            Event::Response {
                url: url.into(),
                status: 200,
            },
            Event::Request {
                method: "POST".into(),
                url: url.into(),
            },
            Event::Response {
                url: url.into(),
                status: 500,
            },
            Event::Failed {
                method: "GET".into(),
                url: url.into(),
                reason: "connect: connection refused".into(),
            },
            Event::Refused {
                url: url.into(),
                code: "not_listed".into(),
            },
            console("log", "hello"),
            console("error", "boom"),
            console("error", "boom"),
            console("warn", "careful"),
        ];
        let found = Problems::read(&events);
        assert_eq!(
            found.errors,
            [Said {
                text: "boom".into(),
                times: 2
            }]
        );
        assert_eq!(found.warnings.len(), 1);
        let requests: Vec<_> = found
            .requests
            .iter()
            .map(|b| (b.method.as_deref(), b.status, b.error.as_deref()))
            .collect();
        assert_eq!(
            requests,
            [
                (Some("POST"), Some(500), None),
                (Some("GET"), None, Some("connect: connection refused")),
                (None, None, Some("refused: not_listed")),
            ]
        );
        assert!(!found.is_clean());
    }

    #[test]
    fn a_page_in_a_loop_cannot_make_the_answer_huge() {
        let events: Vec<Event> = (0..100).map(|i| console("error", &i.to_string())).collect();
        let found = Problems::read(&events);
        assert_eq!(found.errors.len(), MAX_EACH);
        assert_eq!(found.left_out, 100 - MAX_EACH);
    }
}
