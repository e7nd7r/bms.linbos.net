//! CollectionEvent domain type (entomology). A `:Entomology:CollectionEvent` —
//! a collecting event (when/how/where specimens were gathered). Its locality
//! and collectors are resolved on the GraphQL object. Coordinates/dates are
//! stored as strings (surfaced as-is for F3-02).

#[derive(Clone, Debug)]
pub struct CollectionEvent {
    pub collection_id: String,
    pub collection_code: String,
    pub method: Option<String>,
    pub site: Option<String>,
    pub date_collected: Option<String>,
    pub x_coordinate: Option<String>,
    pub y_coordinate: Option<String>,
}
