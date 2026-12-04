//! Conversions between `app.notification.api` messages and domain values.
//! Every malformed value is [`Error::InvalidInput`].

use crate::services::kind::Category;
use crate::services::preference::{CategoryChoices, ChannelChoice};
use app_protobuf::notification::api as pb;
use base::Error;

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
