use url::Url;

/// Which categories of website data to clear.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SiteDataCategories {
    pub cookies: bool,
    pub cache: bool,
    pub storage: bool,
}

impl SiteDataCategories {
    pub const fn is_empty(self) -> bool {
        !self.cookies && !self.cache && !self.storage
    }

    pub fn summary(self) -> String {
        let mut parts = Vec::new();
        if self.cookies {
            parts.push("cookies");
        }
        if self.cache {
            parts.push("cache");
        }
        if self.storage {
            parts.push("site storage");
        }
        match parts.as_slice() {
            [] => String::new(),
            [one] => (*one).to_owned(),
            [first, second] => format!("{first} and {second}"),
            [first, second, third] => format!("{first}, {second}, and {third}"),
            _ => parts.join(", "),
        }
    }
}

/// Whether site data clearing applies globally or to a single site origin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SiteDataScope {
    All,
    Origin(crate::address::WebOrigin),
}

impl SiteDataScope {
    pub fn host_label(&self) -> Option<String> {
        let Self::Origin(origin) = self else {
            return None;
        };
        Url::parse(origin.as_str())
            .ok()?
            .host_str()
            .map(str::to_owned)
    }

    pub fn includes_domain(&self) -> bool {
        let Self::Origin(origin) = self else {
            return false;
        };
        let Ok(url) = Url::parse(origin.as_str()) else {
            return false;
        };
        matches!(
            url.host(),
            Some(url::Host::Domain(domain)) if domain.trim_end_matches('.').contains('.')
        )
    }

    pub fn display_target(&self) -> Option<String> {
        let host = self.host_label()?;
        if self.includes_domain() {
            Some(format!("{host} and its domain"))
        } else {
            Some(host)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_data_categories_empty_and_summary() {
        let none = SiteDataCategories::default();
        assert!(none.is_empty());
        assert_eq!(none.summary(), "");

        let cookies = SiteDataCategories {
            cookies: true,
            cache: false,
            storage: false,
        };
        assert!(!cookies.is_empty());
        assert_eq!(cookies.summary(), "cookies");

        let pair = SiteDataCategories {
            cookies: true,
            cache: false,
            storage: true,
        };
        assert_eq!(pair.summary(), "cookies and site storage");

        let all = SiteDataCategories {
            cookies: true,
            cache: true,
            storage: true,
        };
        assert_eq!(all.summary(), "cookies, cache, and site storage");
    }

    #[test]
    fn site_data_scope_host_label() {
        assert_eq!(SiteDataScope::All.host_label(), None);
        assert!(!SiteDataScope::All.includes_domain());
        assert_eq!(SiteDataScope::All.display_target(), None);

        let origin =
            crate::address::WebOrigin::of(&Url::parse("https://mail.google.com:8443/a").unwrap())
                .unwrap();
        let scope = SiteDataScope::Origin(origin);
        assert_eq!(scope.host_label(), Some("mail.google.com".to_owned()));
        assert!(scope.includes_domain());
        assert_eq!(
            scope.display_target(),
            Some("mail.google.com and its domain".to_owned())
        );

        let local =
            crate::address::WebOrigin::of(&Url::parse("http://a.localhost:8080/x").unwrap())
                .unwrap();
        let local_scope = SiteDataScope::Origin(local);
        assert_eq!(local_scope.host_label(), Some("a.localhost".to_owned()));
        assert!(local_scope.includes_domain());
        assert_eq!(
            local_scope.display_target(),
            Some("a.localhost and its domain".to_owned())
        );

        let bare_local =
            crate::address::WebOrigin::of(&Url::parse("http://localhost:3000/").unwrap()).unwrap();
        let bare_scope = SiteDataScope::Origin(bare_local);
        assert_eq!(bare_scope.host_label(), Some("localhost".to_owned()));
        assert!(!bare_scope.includes_domain());
        assert_eq!(bare_scope.display_target(), Some("localhost".to_owned()));

        let ipv4 =
            crate::address::WebOrigin::of(&Url::parse("http://127.0.0.1:8080/").unwrap()).unwrap();
        let ipv4_scope = SiteDataScope::Origin(ipv4);
        assert_eq!(ipv4_scope.host_label(), Some("127.0.0.1".to_owned()));
        assert!(!ipv4_scope.includes_domain());
        assert_eq!(ipv4_scope.display_target(), Some("127.0.0.1".to_owned()));

        let ipv6 =
            crate::address::WebOrigin::of(&Url::parse("http://[::1]:8080/").unwrap()).unwrap();
        let ipv6_scope = SiteDataScope::Origin(ipv6);
        assert_eq!(ipv6_scope.host_label(), Some("[::1]".to_owned()));
        assert!(!ipv6_scope.includes_domain());
        assert_eq!(ipv6_scope.display_target(), Some("[::1]".to_owned()));
    }
}
