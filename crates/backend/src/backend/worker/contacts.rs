//! Adds contacts and files the answers.

use super::*;

impl Worker {
    /// Files a contact the phone saved, or says why it was not.
    pub(super) fn contact_saved(
        &mut self,
        generation: u64,
        id: String,
        name: String,
        first_name: Option<String>,
        error: Option<String>,
    ) {
        if generation != self.contact_generation {
            return;
        }
        if let Some(error) = error {
            self.emit(Event::Error(
                crate::i18n::gettext(self.locale, "Could not save contact: {error}")
                    .replace("{error}", &error.to_string()),
            ));
            return;
        }
        let contact = Contact {
            id: id.clone(),
            full_name: Some(name.clone()),
            first_name: first_name.filter(|first| !first.is_empty()),
            push_name: None,
            // Saved here, through the phone's address book.
            saved: true,
        };
        if let Err(error) = self.archive.upsert_contact(&contact) {
            log::warn!("could not store the contact: {error}");
        }
        // Preserve the stored push name during contact updates.
        let stored = self.archive.contact(&id).ok().flatten().unwrap_or(contact);
        // Status audiences read the cache, so it learns the contact
        // is saved now.
        self.contacts.insert(id.clone(), stored.clone());
        self.emit(Event::Contacts(vec![stored]));
        self.emit(Event::Info(
            crate::i18n::gettext(self.locale, "Added {name} to contacts")
                .replace("{name}", &name.to_string()),
        ));
        self.emit_chat(&id);
    }

    /// Checks that a typed number is on WhatsApp.
    pub(super) fn new_contact(
        &mut self,
        request: u64,
        phone: String,
        full_name: Option<String>,
        first_name: Option<String>,
        to_phone: bool,
    ) {
        let Some(phone) = crate::util::international_phone(&phone) else {
            self.emit(Event::ContactFailed {
                request,
                error: "Enter a valid international phone number".to_owned(),
            });
            return;
        };
        let Some(client) = self.client.clone() else {
            self.emit(Event::ContactFailed {
                request,
                error: "Not connected to WhatsApp".to_owned(),
            });
            return;
        };
        let commands = self.commands.clone();
        let jid = Jid::pn(&phone);
        let generation = self.contact_generation;
        tokio::spawn(async move {
            // Use WhatsApp's registration check before opening the chat, and open it
            // under the number the check answers with, which need not be the one typed.
            let registered = client
                .contacts()
                .is_on_whatsapp(&[jid])
                .await
                .map(|results| {
                    results
                        .iter()
                        .find(|result| result.is_registered)
                        .map(|result| {
                            registered_number(&phone, &result.jid, result.pn_jid.as_ref())
                        })
                })
                .map_err(|_| "Could not check the number. Please try again.".to_owned());
            let _ = commands.send(Command::ContactChecked {
                generation,
                request,
                phone,
                full_name,
                first_name,
                to_phone,
                registered,
            });
        });
    }

    /// Opens the chat of a checked number, saving the contact when it was named.
    pub(super) fn contact_checked(
        &mut self,
        request: u64,
        phone: String,
        full_name: Option<String>,
        first_name: Option<String>,
        to_phone: bool,
        registered: Result<Option<String>, String>,
    ) {
        let number = match registered {
            Ok(Some(number)) => number,
            Ok(None) => {
                self.emit(Event::ContactFailed {
                    request,
                    error: "This number is not on WhatsApp".to_owned(),
                });
                return;
            }
            Err(error) => {
                self.emit(Event::ContactFailed { request, error });
                return;
            }
        };
        if number != phone {
            log::info!("the number typed is registered on WhatsApp in another form");
        }
        let id = format!("{number}@s.whatsapp.net");
        if let Some(full_name) = full_name.clone() {
            self.save_contact(id.clone(), full_name, first_name, to_phone);
        }
        self.emit(Event::ContactReady {
            request,
            id,
            name: full_name,
        });
    }
}
