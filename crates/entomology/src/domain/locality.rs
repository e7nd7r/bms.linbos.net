//! Locality domain type (entomology). A `:Entomology:Locality` — a named place
//! a collection event occurred at. Leaf entity (no outgoing edges in v1).
//! Coordinates/elevation are stored as strings (surfaced as-is for F3-02).

#[derive(Clone, Debug)]
pub struct Locality {
    pub locality_id: String,
    pub locality_code: String,
    pub name: Option<String>,
    pub country: Option<String>,
    pub state_province: Option<String>,
    pub district: Option<String>,
    pub latitude: Option<String>,
    pub longitude: Option<String>,
    pub elevation: Option<String>,
}
