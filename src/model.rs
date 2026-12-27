use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct MovieSummary {
    pub id: String,
    pub path: String,
    pub code: String,
    pub title: String,
    pub cover_url: String,
    pub release_date: String,
    pub score: Option<f32>,
    pub score_text: String,
    pub tags: Vec<String>,
    pub has_magnet: bool,
    #[serde(default)]
    pub magnets_count: u32,
    #[serde(default)]
    pub duration: u32,
    #[serde(default)]
    pub can_play: bool,
    #[serde(default)]
    pub origin_title: String,
    #[serde(default)]
    pub actors: Vec<String>,
    #[serde(default)]
    pub maker: String,
}

impl MovieSummary {
    pub fn display_title(&self) -> String {
        if self.title.is_empty() {
            self.code.clone()
        } else {
            self.title.clone()
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct LinkItem {
    pub name: String,
    pub url: String,
}

#[derive(Clone, Debug, Default)]
pub struct MagnetItem {
    pub url: String,
    pub name: String,
    pub meta: String,
    pub date: String,
    pub tags: Vec<String>,
    pub size_mb: f64,
    pub files: u32,
}

impl MagnetItem {
    pub fn size_label(&self) -> String {
        if self.size_mb >= 1024.0 {
            format!("{:.2} GB", self.size_mb / 1024.0)
        } else if self.size_mb > 0.0 {
            format!("{:.0} MB", self.size_mb)
        } else {
            self.meta.clone()
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ReviewItem {
    pub id: String,
    pub author: String,
    pub score: u32,
    pub date: String,
    pub likes: u32,
    pub content: String,
    pub like_url: String,
    pub magnets: Vec<String>,
    pub watched_count: u32,
    pub status_title: String,
}

#[derive(Clone, Debug, Default)]
pub struct ReviewsPage {
    pub items: Vec<ReviewItem>,
    pub next_page_url: Option<String>,
    pub notice: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct RelatedGroup {
    pub title: String,
    pub items: Vec<MovieSummary>,
}

#[derive(Clone, Debug, Default)]
pub struct MovieDetail {
    pub id: String,
    pub url: String,
    pub code: String,
    pub title: String,
    pub origin_title: String,
    pub cover_url: String,
    pub release_date: String,
    pub duration: String,
    pub director: Vec<LinkItem>,
    pub maker: Vec<LinkItem>,
    pub publisher: Vec<LinkItem>,
    pub series: Vec<LinkItem>,
    pub score_text: String,
    pub score: Option<f32>,
    pub tags: Vec<LinkItem>,
    pub actors: Vec<LinkItem>,
    pub preview_video: String,
    pub samples: Vec<String>,
    pub sample_thumbs: Vec<String>,
    pub magnets: Vec<MagnetItem>,
    pub csrf_token: String,
    pub review_count: String,
    pub reviews_url: String,
    pub related_groups: Vec<RelatedGroup>,
}

#[derive(Clone, Debug, Default)]
pub struct ListPage {
    pub heading: String,
    pub page: u32,
    pub next_href: Option<String>,
    pub prev_href: Option<String>,
    pub items: Vec<MovieSummary>,
}

#[derive(Clone, Debug, Default)]
pub struct SearchEntity {
    pub name: String,
    pub href: String,
    pub kind: String,
}

#[derive(Clone, Debug, Default)]
pub struct SearchResultPage {
    pub movies: ListPage,
    pub entities: Vec<SearchEntity>,
    pub blocked_message: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ProfileInfo {
    pub username: String,
    pub email: String,
    pub user_type: String,
}

#[derive(Clone, Debug, Default)]
pub struct CloudListItem {
    pub id: String,
    pub name: String,
    pub meta: String,
    pub url: String,
    pub count: usize,
}

#[derive(Clone, Debug, Default)]
pub struct ListOption {
    pub list_id: String,
    pub video_id: String,
    pub checked: bool,
    pub label: String,
}

#[derive(Clone, Debug, Default)]
pub struct CloudPage {
    pub title: String,
    pub movies: Vec<MovieSummary>,
    pub entities: Vec<LinkItem>,
    pub next_href: Option<String>,
    pub batch_url: String,
    pub batch_kind: String,
    pub batch_list_id: String,
    pub batch_confirm: String,
    pub lists: Vec<CloudListItem>,
}

#[derive(Clone, Debug, Default)]
pub struct CloudMutationResult {
    pub success: bool,
    pub message: String,
}

#[derive(Clone, Debug, Default)]
pub struct ActorItem {
    pub id: String,
    pub name: String,
    pub other_name: String,
    pub avatar_url: String,
    pub videos_count: u32,
    pub gender: i32,
}

#[derive(Clone, Debug, Default)]
pub struct ActorGroup {
    pub title: String,
    pub items: Vec<ActorItem>,
}

#[derive(Clone, Debug, Default)]
pub struct ActorBio {
    pub id: String,
    pub name: String,
    pub other_name: String,
    pub avatar_url: String,
    pub birthday: String,
    pub age: String,
    pub blood_type: String,
    pub height: String,
    pub bust: String,
    pub cup: String,
    pub waist: String,
    pub hips: String,
    pub birthplace: String,
    pub twitter: String,
    pub instagram: String,
    pub videos_count: u32,
    pub tags: Vec<LinkItem>,
}

#[derive(Clone, Debug, Default)]
pub struct PublicListInfo {
    pub id: String,
    pub name: String,
    pub movies_count: u32,
    pub views_count: u32,
    pub collections_count: u32,
}
