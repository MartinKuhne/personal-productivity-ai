//! Input/output data-transfer objects for every tool â€” `serde` and `JsonSchema` derives for LLM argument serialisation.
//!
//! Every user-visible string (tool description, per-field description) lives
//! in the per-family `strings` submodule under `registry/builtin/`. The DTOs
//! here reference those consts via `#[schemars(description = ...)]` so the
//! JSON schema the LLM sees is generated from a single source of truth.

use crate::tools::registry::builtin::strings;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum ToolResponse<T> {
    Success { data: T },
    Error { message: String },
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct SearchNotesInput {
    #[schemars(description = strings::FIELD_SEARCH_NOTES_INPUT_QUERY)]
    #[serde(default)]
    pub query: Option<String>,
    #[schemars(description = strings::FIELD_CURSOR_DESCRIPTION)]
    #[serde(default)]
    pub cursor: Option<String>,
}
#[derive(Serialize, Debug, JsonSchema)]
pub struct SearchNotesResponse {
    #[schemars(description = strings::FIELD_SEARCH_NOTES_RESPONSE_MATCHES)]
    pub matches: String,
    #[schemars(description = strings::FIELD_COUNT_DESCRIPTION)]
    pub count: usize,
    #[schemars(description = strings::FIELD_SEARCH_NOTES_RESPONSE_TOTAL)]
    pub total: usize,
    #[schemars(description = strings::FIELD_CURSOR_OUTPUT_DESCRIPTION)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[schemars(description = strings::FIELD_HINT_DESCRIPTION)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct ReadTagsInput {}
#[derive(Serialize, Debug, JsonSchema)]
pub struct ReadTagsResponse {
    pub tags: Vec<String>,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct ListNotesByTagInput {
    #[schemars(description = strings::FIELD_LIST_NOTES_BY_TAG_INPUT_TAG)]
    #[serde(default)]
    pub tag: Option<String>,
    #[schemars(description = strings::FIELD_CURSOR_DESCRIPTION)]
    #[serde(default)]
    pub cursor: Option<String>,
}
#[derive(Serialize, Debug, JsonSchema)]
pub struct ListNotesByTagResponse {
    #[schemars(description = strings::FIELD_LIST_NOTES_BY_TAG_RESPONSE_FILES)]
    #[serde(default)]
    pub files: Vec<String>,
    #[schemars(description = strings::FIELD_COUNT_DESCRIPTION)]
    pub count: usize,
    #[schemars(description = strings::FIELD_TOTAL_DESCRIPTION)]
    pub total: usize,
    #[schemars(description = strings::FIELD_CURSOR_OUTPUT_DESCRIPTION)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[schemars(description = strings::FIELD_HINT_DESCRIPTION)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct ListNotesInput {
    #[schemars(description = strings::FIELD_LIST_NOTES_INPUT_PATH)]
    pub path: String,
    #[schemars(description = strings::FIELD_OFFSET_DESCRIPTION)]
    pub offset: Option<usize>,
    #[schemars(description = strings::FIELD_LIMIT_DESCRIPTION)]
    pub limit: Option<usize>,
}
#[derive(Serialize, Debug, JsonSchema)]
pub struct ListNotesResponse {
    #[schemars(description = strings::FIELD_LIST_NOTES_RESPONSE_FILES)]
    #[serde(default)]
    pub files: Vec<String>,
    #[schemars(description = strings::FIELD_COUNT_DESCRIPTION)]
    pub count: usize,
    #[schemars(description = strings::FIELD_TOTAL_DESCRIPTION)]
    pub total: usize,
    #[schemars(description = strings::FIELD_HINT_DESCRIPTION)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct ReadNoteInput {
    #[schemars(description = strings::FIELD_READ_NOTE_INPUT_PATH)]
    pub path: String,
}
#[derive(Serialize, Debug, JsonSchema)]
pub struct ReadNoteResponse {
    #[schemars(description = strings::FIELD_READ_NOTE_RESPONSE_CONTENT)]
    pub content: String,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct WindowNoteInput {
    #[schemars(description = strings::FIELD_WINDOW_NOTE_INPUT_PATH)]
    pub path: String,
    #[schemars(description = strings::FIELD_WINDOW_NOTE_INPUT_OFFSET)]
    pub offset: Option<usize>,
    #[schemars(description = strings::FIELD_WINDOW_NOTE_INPUT_LIMIT)]
    pub limit: Option<usize>,
}
#[derive(Serialize, Debug, JsonSchema)]
pub struct WindowNoteResponse {
    #[schemars(description = strings::FIELD_WINDOW_NOTE_RESPONSE_CONTENT)]
    pub content: String,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct CreateNoteInput {
    #[schemars(description = strings::FIELD_CREATE_NOTE_INPUT_PATH)]
    pub path: String,
    #[schemars(description = strings::FIELD_CREATE_NOTE_INPUT_CONTENT)]
    pub content: String,
}
#[derive(Serialize, Debug, JsonSchema)]
pub struct CreateNoteResponse {
    pub result: String,
    pub size_bytes: u64,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct InsertIntoNoteInput {
    #[schemars(description = strings::FIELD_INSERT_INTO_NOTE_INPUT_PATH)]
    pub path: String,
    #[schemars(description = strings::FIELD_INSERT_INTO_NOTE_INPUT_OFFSET)]
    pub offset: usize,
    #[schemars(description = strings::FIELD_INSERT_INTO_NOTE_INPUT_LINES)]
    pub lines: Vec<String>,
}
#[derive(Serialize, Debug, JsonSchema)]
pub struct InsertIntoNoteResponse {
    pub result: String,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct MoveNoteInput {
    /// Virtual file path of the source note to move.
    /// Accepts: `source`, `source_path`, `from`.
    #[schemars(description = strings::FIELD_MOVE_NOTE_INPUT_SOURCE)]
    #[serde(alias = "source_path", alias = "from")]
    pub source: String,
    /// Virtual file path of the destination where the note should be moved.
    /// Accepts: `target`, `target_path`, `destination`, `to`.
    #[schemars(description = strings::FIELD_MOVE_NOTE_INPUT_TARGET)]
    #[serde(alias = "target_path", alias = "destination", alias = "to")]
    pub target: String,
}
#[derive(Serialize, Debug, JsonSchema)]
pub struct MoveNoteResponse {
    #[schemars(description = strings::FIELD_MOVE_NOTE_RESPONSE_RESULT)]
    pub result: String,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct WebFetchInput {
    #[schemars(description = strings::FIELD_WEB_FETCH_INPUT_URL)]
    #[serde(default)]
    pub url: Option<String>,
    #[schemars(description = strings::FIELD_WEB_FETCH_INPUT_HEADERS)]
    #[serde(default)]
    pub headers: bool,
    #[schemars(description = strings::FIELD_WEB_FETCH_INPUT_FORCE_REFETCH)]
    #[serde(default)]
    pub force_refetch: bool,
    #[schemars(description = strings::FIELD_WEB_FETCH_INPUT_CURSOR)]
    #[serde(default)]
    pub cursor: Option<String>,
}
#[derive(Serialize, Debug, JsonSchema)]
pub struct WebFetchResponse {
    #[schemars(description = strings::FIELD_WEB_FETCH_RESPONSE_CONTENT)]
    pub content: String,
    #[schemars(description = strings::FIELD_COUNT_DESCRIPTION)]
    pub count: usize,
    #[schemars(description = strings::FIELD_WEB_FETCH_RESPONSE_TOTAL_LINES)]
    pub total_lines: usize,
    #[schemars(description = strings::FIELD_CURSOR_OUTPUT_DESCRIPTION)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[schemars(description = strings::FIELD_HINT_DESCRIPTION)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_headers: Option<std::collections::HashMap<String, String>>,
    #[schemars(description = strings::FIELD_WEB_FETCH_RESPONSE_FROM_CACHE)]
    pub from_cache: bool,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct WebSearchInput {
    #[schemars(description = strings::FIELD_WEB_SEARCH_INPUT_QUERY)]
    #[serde(default)]
    pub query: Option<String>,
    #[schemars(description = strings::FIELD_CURSOR_DESCRIPTION)]
    #[serde(default)]
    pub cursor: Option<String>,
}
#[derive(Serialize, Debug, JsonSchema)]
pub struct WebSearchResponse {
    #[schemars(description = strings::FIELD_WEB_SEARCH_RESPONSE_RESULTS)]
    pub results: String,
    #[schemars(description = strings::FIELD_COUNT_DESCRIPTION)]
    pub count: usize,
    #[schemars(description = strings::FIELD_TOTAL_DESCRIPTION)]
    pub total: usize,
    #[schemars(description = strings::FIELD_CURSOR_OUTPUT_DESCRIPTION)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[schemars(description = strings::FIELD_HINT_DESCRIPTION)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct ReadYamlHeaderInput {
    #[schemars(description = strings::FIELD_READ_YAML_HEADER_INPUT_PATH)]
    pub path: String,
}
#[derive(Serialize, Debug, JsonSchema)]
pub struct ReadYamlHeaderResponse {
    pub content: String,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct WriteYamlHeaderInput {
    #[schemars(description = strings::FIELD_WRITE_YAML_HEADER_INPUT_PATH)]
    pub path: String,
    #[schemars(description = strings::FIELD_WRITE_YAML_HEADER_INPUT_TITLE)]
    pub title: Option<String>,
    #[schemars(description = strings::FIELD_WRITE_YAML_HEADER_INPUT_SUMMARY)]
    pub summary: Option<String>,
    #[schemars(description = strings::FIELD_WRITE_YAML_HEADER_INPUT_TAGS)]
    pub tags: Option<Vec<String>>,
    #[schemars(description = strings::FIELD_WRITE_YAML_HEADER_INPUT_HEADER_DATE)]
    #[serde(rename = "header-date")]
    pub header_date: Option<String>,
}
#[derive(Serialize, Debug, JsonSchema)]
pub struct WriteYamlHeaderResponse {
    pub result: String,
}

/// Input payload for the `get_template` tool.
#[derive(Deserialize, Debug, JsonSchema)]
pub struct GetTemplateInput {
    /// Template name listed in the system context.
    #[schemars(description = strings::FIELD_GET_TEMPLATE_INPUT_NAME)]
    pub name: String,
}

/// Response payload for the `get_template` tool.
#[derive(Serialize, Debug, JsonSchema)]
pub struct GetTemplateResponse {
    /// Matched template file stem.
    #[schemars(description = strings::FIELD_GET_TEMPLATE_RESPONSE_NAME)]
    pub name: String,
    /// Virtual path to the template note (`<system_library>/Templates/<filename>`).
    #[schemars(description = strings::FIELD_GET_TEMPLATE_RESPONSE_PATH)]
    pub path: String,
    /// Optional trimmed YAML `title` from front-matter.
    #[schemars(description = strings::FIELD_GET_TEMPLATE_RESPONSE_TITLE)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Optional trimmed YAML `summary` from front-matter.
    #[schemars(description = strings::FIELD_GET_TEMPLATE_RESPONSE_SUMMARY)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Full template instructions with YAML front-matter stripped when present.
    #[schemars(description = strings::FIELD_GET_TEMPLATE_RESPONSE_CONTENT)]
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CalDavEventDetails {
    pub client: String,
    pub id: String,
    pub href: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub organizer: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct SearchCalendarInput {
    #[schemars(description = strings::FIELD_SEARCH_CALENDAR_INPUT_KEYWORD)]
    #[serde(default)]
    pub keyword: Option<String>,
    #[schemars(description = strings::FIELD_CURSOR_DESCRIPTION)]
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct SearchCalendarResponse {
    #[schemars(description = strings::FIELD_CALENDAR_RESULTS_DESCRIPTION)]
    pub results: Vec<CalDavEventDetails>,
    #[schemars(description = strings::FIELD_COUNT_DESCRIPTION)]
    pub count: usize,
    #[schemars(description = strings::FIELD_TOTAL_DESCRIPTION)]
    pub total: usize,
    #[schemars(description = strings::FIELD_CURSOR_OUTPUT_DESCRIPTION)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[schemars(description = strings::FIELD_HINT_DESCRIPTION)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct GetCalendarInput {
    #[schemars(description = strings::FIELD_GET_CALENDAR_INPUT_START_DATE)]
    #[serde(default)]
    pub start_date: Option<String>,
    #[schemars(description = strings::FIELD_GET_CALENDAR_INPUT_END_DATE)]
    #[serde(default)]
    pub end_date: Option<String>,
    #[schemars(description = strings::FIELD_CURSOR_DESCRIPTION)]
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct GetCalendarResponse {
    #[schemars(description = strings::FIELD_CALENDAR_RESULTS_DESCRIPTION)]
    pub results: Vec<CalDavEventDetails>,
    #[schemars(description = strings::FIELD_COUNT_DESCRIPTION)]
    pub count: usize,
    #[schemars(description = strings::FIELD_TOTAL_DESCRIPTION)]
    pub total: usize,
    #[schemars(description = strings::FIELD_CURSOR_OUTPUT_DESCRIPTION)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[schemars(description = strings::FIELD_HINT_DESCRIPTION)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct GetCalendarItemInput {
    #[schemars(description = strings::FIELD_CALENDAR_HREF_DESC)]
    #[serde(alias = "id")]
    pub href: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct GetCalendarItemResponse {
    pub item: Option<CalDavEventDetails>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct AddCalendarItemInput {
    #[schemars(description = strings::FIELD_CALENDAR_CLIENT_DESC)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    #[schemars(description = strings::FIELD_CALENDAR_SUMMARY_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[schemars(description = strings::FIELD_CALENDAR_START_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    #[schemars(description = strings::FIELD_CALENDAR_END_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
    #[schemars(description = strings::FIELD_CALENDAR_DESCRIPTION_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[schemars(description = strings::FIELD_CALENDAR_LOCATION_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, JsonSchema, PartialEq, Eq)]
pub struct AddCalendarItemResponse {
    pub result: String,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct UpdateCalendarItemInput {
    #[schemars(description = strings::FIELD_CALENDAR_HREF_DESC)]
    #[serde(alias = "id")]
    pub href: String,
    #[schemars(description = strings::FIELD_CALENDAR_CLIENT_DESC)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    #[schemars(description = strings::FIELD_CALENDAR_SUMMARY_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[schemars(description = strings::FIELD_CALENDAR_START_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    #[schemars(description = strings::FIELD_CALENDAR_END_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
    #[schemars(description = strings::FIELD_CALENDAR_DESCRIPTION_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[schemars(description = strings::FIELD_CALENDAR_LOCATION_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, JsonSchema, PartialEq, Eq)]
pub struct UpdateCalendarItemResponse {
    pub result: String,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct DeleteCalendarItemInput {
    #[schemars(description = strings::FIELD_CALENDAR_HREF_DESC)]
    #[serde(alias = "id")]
    pub href: String,
    #[schemars(description = strings::FIELD_CALENDAR_CLIENT_DESC)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, JsonSchema, PartialEq, Eq)]
pub struct DeleteCalendarItemResponse {
    pub result: String,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct SearchEmailInput {
    #[schemars(description = strings::FIELD_SEARCH_EMAIL_INPUT_KEYWORD)]
    #[serde(default)]
    pub keyword: Option<String>,
    #[schemars(description = strings::FIELD_SEARCH_EMAIL_INPUT_FOLDER)]
    #[serde(default)]
    pub folder: Option<String>,
    #[schemars(description = strings::FIELD_SEARCH_EMAIL_INPUT_START_DATE)]
    #[serde(default)]
    pub start_date: Option<String>,
    #[schemars(description = strings::FIELD_SEARCH_EMAIL_INPUT_END_DATE)]
    #[serde(default)]
    pub end_date: Option<String>,
    #[schemars(description = strings::FIELD_SEARCH_EMAIL_INPUT_FROM)]
    #[serde(default)]
    pub from: Option<String>,
    #[schemars(description = strings::FIELD_SEARCH_EMAIL_INPUT_TO)]
    #[serde(default)]
    pub to: Option<String>,
    #[schemars(description = strings::FIELD_SEARCH_EMAIL_INPUT_IS_UNREAD)]
    #[serde(default)]
    pub is_unread: Option<bool>,
    #[schemars(description = strings::FIELD_SEARCH_EMAIL_INPUT_IS_FLAGGED)]
    #[serde(default)]
    pub is_flagged: Option<bool>,
    #[schemars(description = strings::FIELD_CURSOR_DESCRIPTION)]
    #[serde(default)]
    pub cursor: Option<String>,
}
#[derive(Serialize, Debug, JsonSchema)]
pub struct SearchEmailResponse {
    #[schemars(description = strings::FIELD_SEARCH_EMAIL_RESULTS_DESCRIPTION)]
    pub results: Vec<crate::tools::cache::SearchEmailItem>,
    #[schemars(description = strings::FIELD_COUNT_DESCRIPTION)]
    pub count: usize,
    #[schemars(description = strings::FIELD_TOTAL_DESCRIPTION)]
    pub total: usize,
    #[schemars(description = strings::FIELD_CURSOR_OUTPUT_DESCRIPTION)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[schemars(description = strings::FIELD_HINT_DESCRIPTION)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[schemars(description = strings::FIELD_SEARCH_EMAIL_ERRORS_DESCRIPTION)]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct GetEmailByIdInput {
    #[schemars(description = strings::FIELD_GET_EMAIL_BY_ID_INPUT_ID)]
    pub id: String,
}
#[derive(Serialize, Debug, JsonSchema)]
pub struct GetEmailByIdResponse {
    pub result: String,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct SendEmailInput {
    #[schemars(description = strings::FIELD_SEND_EMAIL_INPUT_TO)]
    pub to: String,
    #[schemars(description = strings::FIELD_SEND_EMAIL_INPUT_SUBJECT)]
    pub subject: String,
    #[schemars(description = strings::FIELD_SEND_EMAIL_INPUT_BODY)]
    pub body: String,
}
#[derive(Serialize, Debug, JsonSchema)]
pub struct SendEmailResponse {
    pub result: String,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct DeleteEmailInput {
    pub id: String,
}
#[derive(Serialize, Debug, JsonSchema)]
pub struct DeleteEmailResponse {
    pub result: String,
}

/// One contact representation returned by CardDAV tools.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CardDavContactDetails {
    pub client: String,
    pub id: String,
    pub href: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fn_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tel: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub org: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bday: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub addresses: Vec<AddressInput>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub vcard: String,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct SearchContactInput {
    #[schemars(description = strings::FIELD_SEARCH_CONTACT_INPUT_KEYWORD)]
    #[serde(default)]
    pub keyword: Option<String>,
    #[schemars(description = strings::FIELD_CURSOR_DESCRIPTION)]
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct SearchContactResponse {
    #[schemars(description = strings::FIELD_CONTACT_RESULTS_DESCRIPTION)]
    pub results: Vec<CardDavContactDetails>,
    #[schemars(description = strings::FIELD_COUNT_DESCRIPTION)]
    pub count: usize,
    #[schemars(description = strings::FIELD_TOTAL_DESCRIPTION)]
    pub total: usize,
    #[schemars(description = strings::FIELD_CURSOR_OUTPUT_DESCRIPTION)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[schemars(description = strings::FIELD_HINT_DESCRIPTION)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct GetContactInput {
    #[schemars(description = strings::FIELD_CONTACT_HREF_DESC)]
    #[serde(alias = "id")]
    pub href: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct GetContactResponse {
    pub contact: Option<CardDavContactDetails>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct AddressInput {
    #[schemars(description = strings::FIELD_ADDRESS_TYPE_DESC)]
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub addr_type: Option<String>,
    #[schemars(description = strings::FIELD_ADDRESS_STREET_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub street: Option<String>,
    #[schemars(description = strings::FIELD_ADDRESS_CITY_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub city: Option<String>,
    #[schemars(description = strings::FIELD_ADDRESS_REGION_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[schemars(description = strings::FIELD_ADDRESS_POSTAL_CODE_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub postal_code: Option<String>,
    #[schemars(description = strings::FIELD_ADDRESS_COUNTRY_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    #[schemars(description = strings::FIELD_ADDRESS_PO_BOX_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub po_box: Option<String>,
    #[schemars(description = strings::FIELD_ADDRESS_EXT_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<String>,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct AddContactInput {
    #[schemars(description = strings::FIELD_CONTACT_CLIENT_DESC)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    #[schemars(description = strings::FIELD_CONTACT_NAME_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[schemars(description = strings::FIELD_CONTACT_EMAIL_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[schemars(description = strings::FIELD_CONTACT_PHONE_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phone: Option<String>,
    #[schemars(description = strings::FIELD_CONTACT_COMPANY_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub company: Option<String>,
    #[schemars(description = strings::FIELD_CONTACT_TITLE_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[schemars(description = strings::FIELD_CONTACT_NOTES_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[schemars(description = strings::FIELD_CONTACT_BIRTHDAY_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub birthday: Option<String>,
    #[schemars(description = strings::FIELD_CONTACT_ADDRESSES_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub addresses: Option<Vec<AddressInput>>,
}

#[derive(Serialize, Deserialize, Debug, JsonSchema, PartialEq, Eq)]
pub struct AddContactResponse {
    pub result: String,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct UpdateContactInput {
    #[schemars(description = strings::FIELD_CONTACT_HREF_DESC)]
    #[serde(alias = "id")]
    pub href: String,
    #[schemars(description = strings::FIELD_CONTACT_CLIENT_DESC)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    #[schemars(description = strings::FIELD_CONTACT_NAME_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[schemars(description = strings::FIELD_CONTACT_EMAIL_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[schemars(description = strings::FIELD_CONTACT_PHONE_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phone: Option<String>,
    #[schemars(description = strings::FIELD_CONTACT_COMPANY_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub company: Option<String>,
    #[schemars(description = strings::FIELD_CONTACT_TITLE_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[schemars(description = strings::FIELD_CONTACT_NOTES_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[schemars(description = strings::FIELD_CONTACT_BIRTHDAY_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub birthday: Option<String>,
    #[schemars(description = strings::FIELD_CONTACT_ADDRESSES_DESC)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub addresses: Option<Vec<AddressInput>>,
}

#[derive(Serialize, Deserialize, Debug, JsonSchema, PartialEq, Eq)]
pub struct UpdateContactResponse {
    pub result: String,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct DeleteContactInput {
    #[schemars(description = strings::FIELD_CONTACT_HREF_DESC)]
    #[serde(alias = "id")]
    pub href: String,
    #[schemars(description = strings::FIELD_CONTACT_CLIENT_DESC)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, JsonSchema, PartialEq, Eq)]
pub struct DeleteContactResponse {
    pub result: String,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct GetWeatherInput {
    #[schemars(description = strings::FIELD_WEATHER_INPUT_LOCATION)]
    pub location: String,
    #[schemars(description = strings::FIELD_WEATHER_INPUT_DATE_RANGE)]
    pub date_range: Option<String>,
}
#[derive(Serialize, Debug, JsonSchema)]
pub struct GetWeatherResponse {
    pub result: String,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct PatchNoteInput {
    #[schemars(description = strings::FIELD_PATCH_NOTE_INPUT_PATH)]
    pub path: String,
    #[schemars(description = strings::FIELD_PATCH_NOTE_INPUT_OLD_STRING)]
    pub old_string: String,
    #[schemars(description = strings::FIELD_PATCH_NOTE_INPUT_NEW_STRING)]
    pub new_string: String,
}
#[derive(Serialize, Debug, JsonSchema)]
pub struct PatchNoteResponse {
    pub result: String,
}

#[derive(Deserialize, Debug, JsonSchema)]
pub struct WebDelegateInput {
    #[schemars(description = strings::FIELD_WEB_DELEGATE_INPUT_INSTRUCTION)]
    pub instruction: String,
}
#[derive(Serialize, Debug, JsonSchema)]
pub struct WebDelegateResponse {
    pub result: String,
    /// Structured trace of sub-agent tool calls (FR-014, SC-006).
    #[serde(default)]
    pub tool_calls: Vec<crate::events::DelegateToolCall>,
}

// ---------------------------------------------------------------------------
// Browser automation tools (BRWS-001..008)
// ---------------------------------------------------------------------------

/// `browser_navigate` input â€” drive the persistent page to a URL.
#[derive(Deserialize, Debug, JsonSchema)]
#[cfg(feature = "browser")]
pub struct BrowserNavigateInput {
    #[schemars(description = strings::FIELD_BROWSER_NAVIGATE_INPUT_URL)]
    pub url: String,
}
#[derive(Serialize, Debug, JsonSchema)]
#[cfg(feature = "browser")]
pub struct BrowserNavigateResponse {
    #[schemars(description = strings::FIELD_BROWSER_NAVIGATE_RESPONSE_URL)]
    pub url: String,
    #[schemars(description = strings::FIELD_BROWSER_NAVIGATE_RESPONSE_TITLE)]
    pub title: String,
}

/// `browser_get_page_state` input â€” no parameters.
#[derive(Deserialize, Debug, JsonSchema)]
#[cfg(feature = "browser")]
pub struct BrowserGetPageStateInput {}
#[derive(Serialize, Debug, JsonSchema)]
#[cfg(feature = "browser")]
pub struct BrowserGetPageStateResponse {
    #[schemars(description = strings::FIELD_BROWSER_GET_PAGE_STATE_RESPONSE_URL)]
    pub url: String,
    #[schemars(description = strings::FIELD_BROWSER_GET_PAGE_STATE_RESPONSE_TITLE)]
    pub title: String,
    #[schemars(description = strings::FIELD_BROWSER_GET_PAGE_STATE_RESPONSE_ELEMENTS)]
    pub elements: String,
    #[schemars(description = strings::FIELD_BROWSER_GET_PAGE_STATE_RESPONSE_TOTAL)]
    pub total: usize,
}

/// `browser_click` input â€” CSS selector for a single element.
#[derive(Deserialize, Debug, JsonSchema)]
#[cfg(feature = "browser")]
pub struct BrowserClickInput {
    #[schemars(description = strings::FIELD_BROWSER_CLICK_INPUT_SELECTOR)]
    pub selector: String,
}
#[derive(Serialize, Debug, JsonSchema)]
#[cfg(feature = "browser")]
pub struct BrowserClickResponse {
    pub result: String,
}

/// `browser_fill_input` input â€” selector + text.
#[derive(Deserialize, Debug, JsonSchema)]
#[cfg(feature = "browser")]
pub struct BrowserFillInputInput {
    #[schemars(description = strings::FIELD_BROWSER_FILL_INPUT_INPUT_SELECTOR)]
    pub selector: String,
    #[schemars(description = strings::FIELD_BROWSER_FILL_INPUT_INPUT_TEXT)]
    pub text: String,
}
#[derive(Serialize, Debug, JsonSchema)]
#[cfg(feature = "browser")]
pub struct BrowserFillInputResponse {
    pub result: String,
}

/// `browser_select_dropdown` input â€” selector + option value.
#[derive(Deserialize, Debug, JsonSchema)]
#[cfg(feature = "browser")]
pub struct BrowserSelectDropdownInput {
    #[schemars(description = strings::FIELD_BROWSER_SELECT_DROPDOWN_INPUT_SELECTOR)]
    pub selector: String,
    #[schemars(description = strings::FIELD_BROWSER_SELECT_DROPDOWN_INPUT_VALUE)]
    pub value: String,
}
#[derive(Serialize, Debug, JsonSchema)]
#[cfg(feature = "browser")]
pub struct BrowserSelectDropdownResponse {
    pub result: String,
}

/// `browser_press_key` input â€” keyboard key.
#[derive(Deserialize, Debug, JsonSchema)]
#[cfg(feature = "browser")]
pub struct BrowserPressKeyInput {
    #[schemars(description = strings::FIELD_BROWSER_PRESS_KEY_INPUT_KEY)]
    pub key: String,
}
#[derive(Serialize, Debug, JsonSchema)]
#[cfg(feature = "browser")]
pub struct BrowserPressKeyResponse {
    pub result: String,
}

/// `browser_evaluate_js` input â€” arbitrary JS expression.
#[derive(Deserialize, Debug, JsonSchema)]
#[cfg(feature = "browser")]
pub struct BrowserEvaluateJsInput {
    #[schemars(description = strings::FIELD_BROWSER_EVALUATE_JS_INPUT_SCRIPT)]
    pub script: String,
}
#[derive(Serialize, Debug, JsonSchema)]
#[cfg(feature = "browser")]
pub struct BrowserEvaluateJsResponse {
    /// JSON-encoded result of the script. May be `null`.
    pub result: String,
}

/// `browser_screenshot` input â€” restricted filename.
#[derive(Deserialize, Debug, JsonSchema)]
#[cfg(feature = "browser")]
pub struct BrowserScreenshotInput {
    #[schemars(description = strings::FIELD_BROWSER_SCREENSHOT_INPUT_FILENAME)]
    pub filename: String,
    #[serde(default)]
    #[schemars(description = strings::FIELD_BROWSER_SCREENSHOT_INPUT_FULL_PAGE)]
    pub full_page: bool,
}
#[derive(Serialize, Debug, JsonSchema)]
#[cfg(feature = "browser")]
pub struct BrowserScreenshotResponse {
    #[schemars(description = strings::FIELD_BROWSER_SCREENSHOT_RESPONSE_PATH)]
    pub path: String,
    #[schemars(description = strings::FIELD_BROWSER_SCREENSHOT_RESPONSE_BYTES)]
    pub bytes: usize,
}

// ---------------------------------------------------------------------------
// Interactive user-question tools
// ---------------------------------------------------------------------------

fn default_true() -> bool {
    true
}

/// One structured question presented to the user by `ask_questions`.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct QuestionInput {
    /// Optional caller-supplied identifier for matching answers.
    #[schemars(description = strings::FIELD_QUESTION_INPUT_ID)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Question prompt displayed to the user.
    #[schemars(description = strings::FIELD_QUESTION_INPUT_QUESTION)]
    pub question: String,
    /// Optional predefined choices (empty means free-text-only).
    #[schemars(description = strings::FIELD_QUESTION_INPUT_OPTIONS)]
    #[serde(default)]
    pub options: Vec<String>,
    /// Allow selecting multiple choices (checkboxes) instead of one (radios).
    #[schemars(description = strings::FIELD_QUESTION_INPUT_ALLOW_MULTIPLE)]
    #[serde(default)]
    pub allow_multiple: bool,
    /// Show a free-text input alongside or instead of options.
    #[schemars(description = strings::FIELD_QUESTION_INPUT_ALLOW_FREE_TEXT)]
    #[serde(default = "default_true")]
    pub allow_free_text: bool,
    /// Optional placeholder hint inside the free-text field.
    #[schemars(description = strings::FIELD_QUESTION_INPUT_FREE_TEXT_PLACEHOLDER)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_text_placeholder: Option<String>,
}

/// Input payload for the `ask_questions` tool.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct AskQuestionsInput {
    /// Optional dialog title.
    #[schemars(description = strings::FIELD_ASK_QUESTIONS_INPUT_TITLE)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Optional context explaining why the questions are being asked.
    #[schemars(description = strings::FIELD_ASK_QUESTIONS_INPUT_CONTEXT)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    /// Ordered list of questions to present.
    #[schemars(description = strings::FIELD_ASK_QUESTIONS_INPUT_QUESTIONS)]
    pub questions: Vec<QuestionInput>,
}

/// User's answer for a single question from `ask_questions`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct QuestionAnswer {
    /// Identifier matching the requested question.
    #[schemars(description = strings::FIELD_QUESTION_ANSWER_ID)]
    pub id: String,
    /// Original text of the question.
    #[schemars(description = strings::FIELD_QUESTION_ANSWER_QUESTION)]
    pub question: String,
    /// Selected predefined options in display order.
    #[schemars(description = strings::FIELD_QUESTION_ANSWER_SELECTED_OPTIONS)]
    #[serde(default)]
    pub selected_options: Vec<String>,
    /// Trimmed free-text response, if any.
    #[schemars(description = strings::FIELD_QUESTION_ANSWER_FREE_TEXT)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_text: Option<String>,
}

/// Output payload returned by the `ask_questions` tool.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
pub struct AskQuestionsResponse {
    /// Whether the user cancelled or dismissed the prompt.
    #[schemars(description = strings::FIELD_ASK_QUESTIONS_RESPONSE_CANCELLED)]
    pub cancelled: bool,
    /// Submitted answers (empty when `cancelled` is `true`).
    #[schemars(description = strings::FIELD_ASK_QUESTIONS_RESPONSE_ANSWERS)]
    #[serde(default)]
    pub answers: Vec<QuestionAnswer>,
}
