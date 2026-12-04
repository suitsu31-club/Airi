//! Conversions between `app.notification.api` messages and domain values.
//! Every malformed value is [`Error::InvalidInput`].

use crate::entities::db::inbox_item::InboxItemEntity;
use crate::services::kind::Category;
use crate::services::preference::{CategoryChoices, ChannelChoice};
use app_protobuf::membership::api::PageRequest as PbPageRequest;
use app_protobuf::notification::api as pb;
use base::Error;
use base::rpc::convert::{timestamp, uuid};
use membership::services::page::{Page, PageRequest};

/// A category the request names; unspecified or unknown is invalid.
pub(crate) fn category(value: i32) -> Result<Category, Error> {
    match pb::Category::try_from(value) {
        Ok(pb::Category::Security) => Ok(Category::Security),
        Ok(pb::Category::Membership) => Ok(Category::Membership),
        Ok(pb::Category::Administration) => Ok(Category::Administration),
        Ok(pb::Category::Unspecified) | Err(_) => Err(Error::InvalidInput),
    }
}

/// The wire form of a category.
pub(crate) fn category_proto(category: Category) -> pb::Category {
    match category {
        Category::Security => pb::Category::Security,
        Category::Membership => pb::Category::Membership,
        Category::Administration => pb::Category::Administration,
    }
}

/// The wire form of one category's choices.
pub(crate) fn category_choices(choices: CategoryChoices) -> pb::CategoryPreferences {
    pb::CategoryPreferences {
        category: category_proto(choices.category).into(),
        channels: choices.channels.into_iter().map(channel_choice).collect(),
    }
}

fn channel_choice(choice: ChannelChoice) -> pb::ChannelPreference {
    pb::ChannelPreference {
        channel: choice.channel.0.to_owned(),
        enabled: choice.enabled,
    }
}

/// The page a request asks for; an unset page is the first page of the
/// default size, an empty token the first page.
pub(crate) fn page(page: Option<&PbPageRequest>) -> Result<PageRequest, Error> {
    let Some(page) = page else {
        return Ok(PageRequest::default());
    };
    let after = match page.page_token.as_str() {
        "" => None,
        token => Some(uuid(token)?),
    };
    Ok(PageRequest {
        size: page.page_size,
        after,
    })
}

/// The `next_page_token` of a page: the next `after`, or `""` on the last
/// page.
pub(crate) fn next_page_token<T>(page: &Page<T>) -> String {
    page.next.map(|id| id.to_string()).unwrap_or_default()
}

/// The wire form of an inbox item.
pub(crate) fn inbox_item(item: InboxItemEntity) -> pb::InboxItem {
    pb::InboxItem {
        id: item.id.to_string(),
        kind: item.kind,
        title: item.title,
        body: item.body,
        created_at: Some(timestamp(item.created_at)),
        read_at: item.read_at.map(timestamp),
    }
}

/// A count as the wire carries it, saturated.
pub(crate) fn count(count: u64) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}
