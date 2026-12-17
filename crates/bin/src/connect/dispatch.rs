use std::path::Path;

use ranki_core::FsrsScheduler;
use ranki_model::MathSyntax;
use ranki_storage::Collection;
use serde_json::Value;
use serde_json::json;

use crate::connect::actions::card_state::change_deck;
use crate::connect::actions::card_state::set_suspended;
use crate::connect::actions::cards::answer_cards;
use crate::connect::actions::cards::bury_cards;
use crate::connect::actions::cards::cards_info;
use crate::connect::actions::cards::find_cards;
use crate::connect::actions::cards::get_num_cards_reviewed_today;
use crate::connect::actions::decks::clone_deck_config;
use crate::connect::actions::decks::create_deck;
use crate::connect::actions::decks::create_deck_config;
use crate::connect::actions::decks::deck_config_names;
use crate::connect::actions::decks::deck_names;
use crate::connect::actions::decks::deck_names_and_ids;
use crate::connect::actions::decks::delete_deck;
use crate::connect::actions::decks::get_deck_config;
use crate::connect::actions::decks::rename_deck;
use crate::connect::actions::decks::save_deck_config;
use crate::connect::actions::decks::set_deck_config_id;
use crate::connect::actions::media::get_media_files_directory;
use crate::connect::actions::media::retrieve_media_file;
use crate::connect::actions::media::store_media_file;
use crate::connect::actions::models::model_field_names;
use crate::connect::actions::models::model_names;
use crate::connect::actions::notes::add_note;
use crate::connect::actions::notes::add_tags;
use crate::connect::actions::notes::can_add_notes;
use crate::connect::actions::notes::delete_notes;
use crate::connect::actions::notes::find_notes;
use crate::connect::actions::notes::notes_info;
use crate::connect::actions::notes::remove_tags;
use crate::connect::actions::notes::update_note_fields;
use crate::connect::actions::notes::update_note_tags;
use crate::connect::rpc::API_VERSION;
use crate::connect::rpc::RpcError;
use crate::connect::rpc::RpcRequest;
use crate::connect::rpc::RpcResponse;
#[cfg(test)]
use crate::connect::rpc::parse_request;
use crate::error::ErrorCode;
use crate::error::InterfaceError;

const EMPTY_PARAMS: Value = Value::Null;

pub struct ActionContext<'a> {
    pub store: &'a mut Collection,
    pub media_dir: &'a Path,
    pub scheduler: &'a FsrsScheduler,
    pub math_syntax: MathSyntax,
}

impl ActionContext<'_> {
    pub fn dispatch_request(&mut self, request: &RpcRequest) -> RpcResponse {
        let params = request.params.as_ref().unwrap_or(&EMPTY_PARAMS);
        match self.dispatch(&request.action, params) {
            Ok(result) => RpcResponse::ok(result),
            Err(error) => RpcResponse::error(error),
        }
    }

    fn dispatch(
        &mut self,
        action: &str,
        params: &Value,
    ) -> Result<Value, RpcError> {
        if let Some(result) = dispatch_without_store(action) {
            return result;
        }
        match action {
            "deckNames" => deck_names(self),
            "deckNamesAndIds" => deck_names_and_ids(self),
            "modelNames" => model_names(self),
            "modelFieldNames" => model_field_names(self, params),
            "addNote" => add_note(self, params),
            "updateNoteFields" => update_note_fields(self, params),
            "findNotes" => find_notes(self, params),
            "notesInfo" => notes_info(self, params),
            "deleteNotes" => delete_notes(self, params),
            "canAddNotes" => can_add_notes(self, params),
            "addTags" => add_tags(self, params),
            "removeTags" => remove_tags(self, params),
            "updateNoteTags" => update_note_tags(self, params),
            "findCards" => find_cards(self, params),
            "cardsInfo" => cards_info(self, params),
            "answerCards" => answer_cards(self, params),
            "buryCards" => bury_cards(self, params),
            "getNumCardsReviewedToday" => get_num_cards_reviewed_today(self),
            "createDeck" => create_deck(self, params),
            "renameDeck" => rename_deck(self, params),
            "deleteDeck" => delete_deck(self, params),
            "getDeckConfig" => get_deck_config(self, params),
            "saveDeckConfig" => save_deck_config(self, params),
            "deckConfigNames" => deck_config_names(self),
            "createDeckConfig" => create_deck_config(self, params),
            "setDeckConfigId" => set_deck_config_id(self, params),
            "cloneDeckConfig" => clone_deck_config(self, params),
            "storeMediaFile" => store_media_file(self.media_dir, params),
            "retrieveMediaFile" => retrieve_media_file(self.media_dir, params),
            "getMediaFilesDirectory" => {
                Ok(get_media_files_directory(self.media_dir))
            }
            "suspend" => {
                let suspend = params
                    .get("suspend")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                set_suspended(self, params, suspend)
            }
            "unsuspend" => {
                set_suspended(self, params, false)?;
                Ok(Value::Null)
            }
            "changeDeck" => change_deck(self, params),
            _ => Err(InterfaceError::new(
                ErrorCode::Unsupported,
                format!("unsupported action: {action}"),
            )),
        }
    }
}

#[cfg(test)]
#[expect(
    clippy::too_many_arguments,
    reason = "request dispatch shares the server's explicit inputs"
)]
pub fn handle_body(
    store: &mut Collection,
    media_dir: &Path,
    body: &[u8],
    scheduler: &FsrsScheduler,
    math_syntax: MathSyntax,
) -> RpcResponse {
    let request = match parse_request(body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    let mut context = ActionContext {
        store,
        media_dir,
        scheduler,
        math_syntax,
    };
    context.dispatch_request(&request)
}

pub fn dispatch_without_store(action: &str) -> Option<Result<Value, RpcError>> {
    match action {
        "version" => Some(Ok(json!(API_VERSION))),
        _ => None,
    }
}
