//! Showcase: "3D Paris" (`mln-rs-building` + `mln-rs-gltf` + `mln-rs-particles`).
//!
//! Worldwide Overture Maps 3D roofed buildings served directly over PMTiles,
//! paired with 24 approved 3D Paris landmarks from Open Landmarks (`.glb`) and
//! interactive weather particles.

use std::time::Duration;

use mln_building::LAYER_TYPE as BUILDING_LAYER_TYPE;
use mln_engine::camera::{AnimationOptions, CameraOptions, CameraUpdate, CameraUpdateMode, GesturePhase};
use mln_gltf::LAYER_TYPE as GLTF_LAYER_TYPE;
use mln_particles::PARTICLE_VOLUME_LAYER_TYPE;
use mln_style::geo::LatLng;
use mln_style::types::VisibilityType;
use mln_style::{Edit, Style};

use crate::lab::{
    Control, ControlValue, HostState, LabEffect, MapPopup, Probe, ProbeCx, ProbeMeta, QueryHit, SegmentOption,
    TapEvent, log_sent,
};

/// Overture Maps worldwide buildings PMTiles archive.
///
/// Note: Overture's public S3 bucket enforces a 60-day release retention policy
/// on dated release prefixes, so this release date should be refreshed when a
/// release ages out.
const OVERTURE_BUILDINGS_PMTILES_URL: &str =
    "pmtiles://https://overturemaps-extras-us-west-2.s3.us-west-2.amazonaws.com/tiles/2026-11-18.0/buildings.pmtiles";

/// Open Landmarks CDN host for pinned release `approved-fd6e38c32192e8605389`.
const OPEN_LANDMARKS_ORIGIN: &str = "https://open-landmarks.benmaps.fr";

const OVERTURE_SOURCE: &str = "lab-paris-3d-overture-buildings";
const LANDMARKS_SOURCE: &str = "lab-paris-3d-landmarks";

const OVERTURE_BUILDINGS_LAYER: &str = "lab-paris-3d-overture-buildings";
const OVERTURE_BUILDING_PARTS_LAYER: &str = "lab-paris-3d-overture-building-parts";
const LANDMARKS_LAYER: &str = "lab-paris-3d-landmarks";
const WEATHER_LAYER: &str = "lab-paris-3d-weather";

const OWNED_LAYERS: &[&str] =
    &[WEATHER_LAYER, LANDMARKS_LAYER, OVERTURE_BUILDING_PARTS_LAYER, OVERTURE_BUILDINGS_LAYER];

struct Viewpoint {
    id: &'static str,
    label: &'static str,
    lon: f64,
    lat: f64,
    zoom: f64,
    pitch: f64,
    bearing: f64,
}

const VIEWPOINTS: &[Viewpoint] = &[
    Viewpoint {
        id: "eiffel",
        label: "Eiffel Tower",
        lon: 2.2945,
        lat: 48.8583,
        zoom: 15.6,
        pitch: 60.0,
        bearing: 36.0,
    },
    Viewpoint { id: "louvre", label: "Louvre", lon: 2.3358, lat: 48.8610, zoom: 16.0, pitch: 58.0, bearing: 112.0 },
    Viewpoint {
        id: "notre-dame",
        label: "Notre-Dame",
        lon: 2.3498,
        lat: 48.8531,
        zoom: 16.3,
        pitch: 60.0,
        bearing: -38.0,
    },
    Viewpoint {
        id: "arc",
        label: "Arc de Triomphe",
        lon: 2.2950,
        lat: 48.8738,
        zoom: 16.4,
        pitch: 60.0,
        bearing: 118.0,
    },
];

struct LandmarkDef {
    id: &'static str,
    name: &'static str,
    lon: f64,
    lat: f64,
    /// Heading declared by Open Landmarks (models use `X east / Y up / Z south`).
    heading: f64,
    height_m: f64,
    model_path: &'static str,
    /// Simplified exterior rings (3 m Douglas-Peucker) of the asset's
    /// `replacementFootprint` polygons for carving out underlying Overture buildings.
    footprints: &'static [&'static [[f64; 2]]],
}

/// The 24 approved Paris landmarks from Open Landmarks release
/// `approved-fd6e38c32192e8605389` (CC-BY-4.0 / ODbL-1.0).
///
/// Kept with `arc-de-triomphe`'s 4-vertex footprint first so the `distance`
/// filter establishes a tight upper bound cheaply before bounding-box culling
/// the remaining polygons.
#[expect(clippy::unreadable_literal, reason = "geographic coordinates from Open Landmarks index")]
const LANDMARKS: &[LandmarkDef] = &[
    LandmarkDef {
        id: "arc-de-triomphe",
        name: "Arc de Triomphe",
        lon: 2.2950373,
        lat: 48.8737774,
        heading: 0.0,
        height_m: 50.0,
        model_path: "/models/arc-de-triomphe/a4be7f4e0f4e6a8aba6c928f61a84f9c7624c133c9370131f0f8cb03abf57fab/low.glb",
        footprints: &[&[[2.295067, 48.873520], [2.295351, 48.873930], [2.295018, 48.874036], [2.294720, 48.873628]]],
    },
    LandmarkDef {
        id: "centre-georges-pompidou",
        name: "Centre Georges Pompidou",
        lon: 2.3524396,
        lat: 48.8605303,
        heading: 0.0,
        height_m: 42.4,
        model_path: "/models/centre-georges-pompidou/a40a4fd387f54725e7649758f08491bb9c5b6b3b3bb1b0bea60f82ea076d8293/low.glb",
        footprints: &[&[
            [2.352448, 48.859726],
            [2.351657, 48.859915],
            [2.352304, 48.861102],
            [2.352247, 48.861116],
            [2.352302, 48.861218],
            [2.352369, 48.861171],
            [2.352455, 48.861321],
            [2.353222, 48.861150],
        ]],
    },
    LandmarkDef {
        id: "eiffel-tower",
        name: "Tour Eiffel",
        lon: 2.2944962,
        lat: 48.8582621,
        heading: 0.0,
        height_m: 330.0,
        model_path: "/models/eiffel-tower/71f15c766e62ab883c2cb8c817d739af2448f370af3c45923d65b256d389972f/low.glb",
        footprints: &[&[
            [2.294282, 48.857625],
            [2.294514, 48.857475],
            [2.294741, 48.857629],
            [2.294655, 48.857717],
            [2.294671, 48.857791],
            [2.294884, 48.858030],
            [2.295200, 48.858156],
            [2.295334, 48.858170],
            [2.295463, 48.858118],
            [2.295690, 48.858272],
            [2.295457, 48.858421],
            [2.295211, 48.858378],
            [2.294889, 48.858496],
            [2.294660, 48.858729],
            [2.294715, 48.858896],
            [2.294483, 48.859045],
            [2.294257, 48.858893],
            [2.294332, 48.858812],
            [2.294317, 48.858733],
            [2.294102, 48.858494],
            [2.293784, 48.858370],
            [2.293651, 48.858359],
            [2.293536, 48.858403],
            [2.293312, 48.858248],
            [2.293543, 48.858100],
            [2.293783, 48.858144],
            [2.294144, 48.857999],
            [2.294331, 48.857791],
        ]],
    },
    LandmarkDef {
        id: "grand-palais",
        name: "Grand Palais",
        lon: 2.3123781,
        lat: 48.8661582,
        heading: 0.0,
        height_m: 60.0,
        model_path: "/models/grand-palais/2286b5fff1afa7288983e9efd8331663e95fc911a65c1c0f38477b6373214695/low.glb",
        footprints: &[&[
            [2.311178, 48.866680],
            [2.312028, 48.866636],
            [2.312057, 48.867126],
            [2.312161, 48.867193],
            [2.312768, 48.867221],
            [2.313078, 48.867130],
            [2.313235, 48.867137],
            [2.313229, 48.867042],
            [2.313327, 48.867070],
            [2.313254, 48.866404],
            [2.313321, 48.866397],
            [2.313350, 48.866305],
            [2.313262, 48.866247],
            [2.313230, 48.865951],
            [2.313296, 48.865858],
            [2.313183, 48.865821],
            [2.313102, 48.865150],
            [2.313015, 48.865194],
            [2.312997, 48.865098],
            [2.312843, 48.865122],
            [2.312518, 48.865073],
            [2.311922, 48.865151],
            [2.311836, 48.865229],
            [2.311921, 48.865715],
            [2.311201, 48.865740],
        ]],
    },
    LandmarkDef {
        id: "grande-arche",
        name: "Grande Arche de la Défense",
        lon: 2.2358742,
        lat: 48.8925647,
        heading: 0.0,
        height_m: 110.0,
        model_path: "/models/grande-arche/0a058c95fbb4908dc6f3c66ea6d78559ca79f597a54ed1c9e9b534ef141ae989/low.glb",
        footprints: &[&[[2.234840, 48.892424], [2.235613, 48.893239], [2.236909, 48.892705], [2.236136, 48.891890]]],
    },
    LandmarkDef {
        id: "hotel-de-ville",
        name: "Hôtel de Ville",
        lon: 2.3525602,
        lat: 48.8564353,
        heading: 0.0,
        height_m: 50.0,
        model_path: "/models/hotel-de-ville/ac28ac8f837290962d086a8b402d6f6657f3d4a43cb6074f5209b259db012a70/low.glb",
        footprints: &[&[
            [2.352527, 48.855744],
            [2.352513, 48.855802],
            [2.352382, 48.855834],
            [2.351937, 48.855941],
            [2.351897, 48.855894],
            [2.351669, 48.855953],
            [2.351841, 48.856181],
            [2.351893, 48.856285],
            [2.351816, 48.856301],
            [2.352098, 48.856815],
            [2.352172, 48.856809],
            [2.352342, 48.857161],
            [2.353385, 48.856904],
            [2.353234, 48.856639],
            [2.353281, 48.856616],
            [2.352732, 48.855696],
        ]],
    },
    LandmarkDef {
        id: "invalides",
        name: "Hôtel des Invalides",
        lon: 2.3126427,
        lat: 48.8559178,
        heading: 0.0,
        height_m: 100.0,
        model_path: "/models/invalides/4673e937402e82658ed482221cf92652667c2135fa197669464e42e792e49d7d/low.glb",
        footprints: &[&[
            [2.312222, 48.855271],
            [2.312383, 48.855262],
            [2.312349, 48.855372],
            [2.312411, 48.855422],
            [2.312467, 48.855914],
            [2.312340, 48.855919],
            [2.312332, 48.855848],
            [2.312190, 48.855855],
            [2.312145, 48.855433],
            [2.312038, 48.855440],
            [2.311969, 48.854849],
            [2.310631, 48.854912],
            [2.310754, 48.855993],
            [2.310921, 48.856027],
            [2.311274, 48.856010],
            [2.311283, 48.856092],
            [2.311338, 48.856089],
            [2.311439, 48.857008],
            [2.311384, 48.857011],
            [2.311405, 48.857172],
            [2.311636, 48.857160],
            [2.311635, 48.857120],
            [2.312547, 48.857074],
            [2.312650, 48.857120],
            [2.312907, 48.857108],
            [2.312999, 48.857051],
            [2.313902, 48.857006],
            [2.313907, 48.857048],
            [2.314141, 48.857036],
            [2.314121, 48.856873],
            [2.314068, 48.856876],
            [2.313965, 48.855961],
            [2.314019, 48.855960],
            [2.314010, 48.855880],
            [2.314477, 48.855861],
            [2.314349, 48.854733],
            [2.313059, 48.854796],
            [2.313128, 48.855382],
            [2.313017, 48.855388],
            [2.313065, 48.855812],
            [2.312930, 48.855820],
            [2.312936, 48.855891],
            [2.312808, 48.855899],
            [2.312752, 48.855407],
            [2.312805, 48.855348],
            [2.312745, 48.855245],
            [2.312906, 48.855236],
            [2.312854, 48.854784],
            [2.312542, 48.854737],
            [2.312169, 48.854818],
        ]],
    },
    LandmarkDef {
        id: "la-canopee-des-halles",
        name: "La Canopée des Halles",
        lon: 2.3471500,
        lat: 48.8618994,
        heading: 0.0,
        height_m: 15.3,
        model_path: "/models/la-canopee-des-halles/3d25a45480f2cb73332ff07802315ea31676a890abf5cf653e27f2b5cd0dd9d7/low.glb",
        footprints: &[&[
            [2.347789, 48.861519],
            [2.347730, 48.861210],
            [2.347552, 48.861104],
            [2.346020, 48.861468],
            [2.346368, 48.862052],
            [2.346654, 48.862697],
            [2.348245, 48.862318],
            [2.348250, 48.862197],
            [2.348122, 48.861958],
            [2.347768, 48.861681],
        ]],
    },
    LandmarkDef {
        id: "louvre",
        name: "Palais du Louvre",
        lon: 2.3358499,
        lat: 48.8610213,
        heading: 0.0,
        height_m: 38.0,
        model_path: "/models/louvre/939792760173337fa509313ba2a0523695914f5a6568605796064a861244e2f4/low.glb",
        footprints: &[&[
            [2.335174, 48.862011],
            [2.335361, 48.862358],
            [2.335053, 48.862427],
            [2.333645, 48.862912],
            [2.333590, 48.862843],
            [2.332064, 48.863326],
            [2.332242, 48.863572],
            [2.337935, 48.861736],
            [2.337693, 48.861278],
            [2.338536, 48.861097],
            [2.338552, 48.861127],
            [2.338744, 48.861083],
            [2.338776, 48.861113],
            [2.339061, 48.861047],
            [2.339058, 48.861010],
            [2.339254, 48.860963],
            [2.339236, 48.860932],
            [2.339701, 48.860827],
            [2.339750, 48.860923],
            [2.340011, 48.860866],
            [2.339242, 48.859382],
            [2.337102, 48.859867],
            [2.337142, 48.859959],
            [2.336982, 48.859993],
            [2.336694, 48.859457],
            [2.330701, 48.860895],
            [2.330627, 48.860835],
            [2.330324, 48.860933],
            [2.330493, 48.861163],
            [2.332011, 48.860773],
            [2.332118, 48.860875],
            [2.332915, 48.860689],
            [2.332861, 48.860510],
            [2.333210, 48.860459],
            [2.334112, 48.860219],
            [2.334377, 48.860704],
            [2.334423, 48.860748],
            [2.334500, 48.860741],
            [2.336714, 48.860166],
            [2.337032, 48.860148],
            [2.337051, 48.860096],
            [2.337199, 48.860064],
            [2.337436, 48.860438],
            [2.337395, 48.860480],
            [2.337463, 48.860646],
            [2.337601, 48.860763],
            [2.337740, 48.861033],
            [2.337750, 48.861152],
            [2.337453, 48.861177],
            [2.337389, 48.861236],
            [2.336333, 48.861502],
            [2.336212, 48.861498],
            [2.335994, 48.861589],
            [2.335049, 48.861820],
        ]],
    },
    LandmarkDef {
        id: "madeleine",
        name: "Église de la Madeleine",
        lon: 2.3244655,
        lat: 48.8700280,
        heading: 0.0,
        height_m: 36.2,
        model_path: "/models/madeleine/c21f0a6248a6d2124ab6159430bc832d2907b8167bc79edc65803a99a777a2a8/low.glb",
        footprints: &[&[[2.324353, 48.869424], [2.323820, 48.869591], [2.324578, 48.870632], [2.325111, 48.870465]]],
    },
    LandmarkDef {
        id: "musee-dorsay",
        name: "Musée d'Orsay",
        lon: 2.3265366,
        lat: 48.8599291,
        heading: 0.0,
        height_m: 35.0,
        model_path: "/models/musee-dorsay/5f1b7b156a569816360b21e90ac71a7f5690f8ed3cb91bc31c323e03675d6baa/low.glb",
        footprints: &[&[
            [2.326097, 48.860449],
            [2.325727, 48.860546],
            [2.325572, 48.860320],
            [2.325387, 48.860376],
            [2.325179, 48.860078],
            [2.325362, 48.860023],
            [2.325293, 48.859926],
            [2.327450, 48.859291],
            [2.327859, 48.859915],
        ]],
    },
    LandmarkDef {
        id: "notre-dame",
        name: "Cathédrale Notre-Dame de Paris",
        lon: 2.3499096,
        lat: 48.8529729,
        heading: 0.0,
        height_m: 96.0,
        model_path: "/models/notre-dame/2f06292a32c5e248e719afcc2f8535094da25d7e390143dce9f3e4c52b56fe8d/low.glb",
        footprints: &[&[
            [2.349111, 48.853038],
            [2.348980, 48.853052],
            [2.348959, 48.853097],
            [2.349208, 48.853435],
            [2.349276, 48.853451],
            [2.349305, 48.853404],
            [2.349436, 48.853399],
            [2.349460, 48.853349],
            [2.349485, 48.853384],
            [2.350647, 48.853028],
            [2.350779, 48.852895],
            [2.350772, 48.852783],
            [2.350544, 48.852620],
            [2.350361, 48.852618],
            [2.350202, 48.852674],
            [2.350181, 48.852578],
            [2.350263, 48.852554],
            [2.350205, 48.852470],
            [2.350126, 48.852493],
            [2.350080, 48.852423],
            [2.349959, 48.852458],
            [2.350006, 48.852530],
            [2.349920, 48.852523],
            [2.349814, 48.852590],
            [2.349899, 48.852711],
            [2.349981, 48.852687],
            [2.350013, 48.852731],
            [2.349560, 48.852854],
        ]],
    },
    LandmarkDef {
        id: "opera-garnier",
        name: "Opéra Garnier",
        lon: 2.3317167,
        lat: 48.8720173,
        heading: 0.0,
        height_m: 58.0,
        model_path: "/models/opera-garnier/181bf8708e990841e14b6ae9bcdfb545bfc41f91248df5f5126a14174de32eb8/low.glb",
        footprints: &[&[
            [2.332350, 48.871480],
            [2.331621, 48.871328],
            [2.331574, 48.871408],
            [2.331512, 48.871394],
            [2.331343, 48.871786],
            [2.331182, 48.871742],
            [2.331164, 48.871814],
            [2.331064, 48.871871],
            [2.331110, 48.871945],
            [2.331067, 48.872011],
            [2.331238, 48.872032],
            [2.331059, 48.872434],
            [2.331138, 48.872449],
            [2.331167, 48.872632],
            [2.331314, 48.872660],
            [2.331346, 48.872576],
            [2.331595, 48.872623],
            [2.331554, 48.872705],
            [2.331706, 48.872731],
            [2.331873, 48.872584],
            [2.331949, 48.872598],
            [2.332118, 48.872195],
            [2.332270, 48.872240],
            [2.332274, 48.872173],
            [2.332397, 48.872097],
            [2.332338, 48.872023],
            [2.332394, 48.871965],
            [2.332225, 48.871950],
            [2.332393, 48.871559],
            [2.332320, 48.871549],
        ]],
    },
    LandmarkDef {
        id: "palais-bourbon",
        name: "Palais Bourbon",
        lon: 2.3182887,
        lat: 48.8616293,
        heading: 0.0,
        height_m: 27.4,
        model_path: "/models/palais-bourbon/98f273a7a2bc73e979a7018d3eee95b89d4ca71ddd7c5fe39486c5edec6ca0e5/low.glb",
        footprints: &[&[
            [2.318184, 48.862268],
            [2.318414, 48.862192],
            [2.318560, 48.862403],
            [2.319079, 48.862240],
            [2.318972, 48.862099],
            [2.319107, 48.862078],
            [2.319221, 48.862007],
            [2.319145, 48.861956],
            [2.319365, 48.861879],
            [2.318721, 48.860807],
            [2.318234, 48.860874],
            [2.318209, 48.860842],
            [2.317140, 48.860916],
            [2.317161, 48.861033],
            [2.317325, 48.861017],
            [2.317361, 48.861171],
            [2.317196, 48.861188],
            [2.317283, 48.861546],
            [2.317455, 48.861528],
            [2.317484, 48.861642],
            [2.317309, 48.861658],
            [2.317318, 48.861697],
            [2.317408, 48.861732],
            [2.317594, 48.861713],
            [2.317583, 48.861661],
            [2.318152, 48.861632],
            [2.318246, 48.862069],
            [2.318174, 48.862076],
            [2.318106, 48.861990],
            [2.317669, 48.862043],
            [2.317709, 48.862211],
            [2.318067, 48.862176],
            [2.318139, 48.862282],
        ]],
    },
    LandmarkDef {
        id: "palais-de-chaillot",
        name: "Palais de Chaillot",
        lon: 2.2883457,
        lat: 48.8621983,
        heading: 0.0,
        height_m: 30.0,
        model_path: "/models/palais-de-chaillot/3d1dc22e7e5d1cb4980fb9409979db4efbd33b0538185f7512720fa07d22a78a/low.glb",
        footprints: &[
            &[
                [2.287267, 48.861996],
                [2.287207, 48.862052],
                [2.287276, 48.862098],
                [2.287241, 48.862169],
                [2.287433, 48.862300],
                [2.287542, 48.862280],
                [2.287609, 48.862328],
                [2.288048, 48.862047],
                [2.287979, 48.862001],
                [2.288021, 48.861927],
                [2.287878, 48.861883],
                [2.287827, 48.861795],
                [2.287713, 48.861821],
                [2.287634, 48.861780],
                [2.287310, 48.861512],
                [2.287104, 48.861241],
                [2.287031, 48.860889],
                [2.287333, 48.860608],
                [2.287263, 48.860560],
                [2.287273, 48.860495],
                [2.287060, 48.860360],
                [2.286748, 48.860586],
                [2.286797, 48.860620],
                [2.286645, 48.860858],
                [2.286633, 48.861050],
                [2.286847, 48.861494],
                [2.287356, 48.861958],
            ],
            &[
                [2.290892, 48.863241],
                [2.291102, 48.863105],
                [2.290854, 48.862936],
                [2.290808, 48.862966],
                [2.290708, 48.862925],
                [2.290329, 48.863104],
                [2.289879, 48.863082],
                [2.289463, 48.862945],
                [2.289059, 48.862737],
                [2.288915, 48.862633],
                [2.288954, 48.862560],
                [2.288822, 48.862522],
                [2.288760, 48.862428],
                [2.288646, 48.862454],
                [2.288533, 48.862415],
                [2.288141, 48.862687],
                [2.288210, 48.862734],
                [2.288176, 48.862805],
                [2.288369, 48.862936],
                [2.288423, 48.862954],
                [2.288478, 48.862915],
                [2.288595, 48.862958],
                [2.288698, 48.862864],
                [2.289245, 48.863155],
                [2.289824, 48.863335],
                [2.290288, 48.863370],
                [2.290790, 48.863230],
                [2.290847, 48.863270],
            ],
        ],
    },
    LandmarkDef {
        id: "palais-de-justice",
        name: "Palais de Justice de Paris",
        lon: 2.3444780,
        lat: 48.8558030,
        heading: 0.0,
        height_m: 42.0,
        model_path: "/models/palais-de-justice/85ae0299faa0569292a60502487f648aabddbb7032c0c6fac59377fdb409d987/low.glb",
        footprints: &[&[
            [2.344826, 48.854513],
            [2.344700, 48.854496],
            [2.343919, 48.854846],
            [2.344031, 48.854953],
            [2.342967, 48.855492],
            [2.343143, 48.855716],
            [2.343039, 48.855752],
            [2.343269, 48.856047],
            [2.343094, 48.856126],
            [2.343187, 48.856243],
            [2.343132, 48.856256],
            [2.343447, 48.856571],
            [2.343645, 48.856518],
            [2.343874, 48.856811],
            [2.345373, 48.856524],
            [2.345392, 48.856455],
            [2.345539, 48.856467],
            [2.345568, 48.856412],
            [2.346247, 48.856213],
            [2.345894, 48.855638],
            [2.345398, 48.855807],
            [2.345344, 48.855739],
            [2.345441, 48.855708],
            [2.345302, 48.855536],
            [2.345209, 48.855572],
            [2.345156, 48.855506],
            [2.345654, 48.855332],
        ]],
    },
    LandmarkDef {
        id: "palais-du-luxembourg",
        name: "Palais du Luxembourg",
        lon: 2.3372611,
        lat: 48.8484740,
        heading: 0.0,
        height_m: 32.0,
        model_path: "/models/palais-du-luxembourg/180118ce13b83a8fcf6757b0dc8ff1b3b343484b59ba660bdc82a0d5c2b6a0ea/low.glb",
        footprints: &[&[
            [2.336363, 48.849221],
            [2.336940, 48.849235],
            [2.336950, 48.849169],
            [2.337403, 48.849184],
            [2.337735, 48.849147],
            [2.337753, 48.849213],
            [2.337953, 48.849206],
            [2.337945, 48.849070],
            [2.337878, 48.849072],
            [2.337852, 48.848601],
            [2.337918, 48.848600],
            [2.337908, 48.848416],
            [2.337846, 48.848418],
            [2.337841, 48.848332],
            [2.337904, 48.848331],
            [2.337894, 48.848148],
            [2.337829, 48.848150],
            [2.337824, 48.848059],
            [2.337888, 48.848058],
            [2.337878, 48.847867],
            [2.337598, 48.847873],
            [2.337604, 48.847983],
            [2.337354, 48.847988],
            [2.337333, 48.847952],
            [2.336940, 48.847998],
            [2.336935, 48.847889],
            [2.336658, 48.847895],
            [2.336668, 48.848084],
            [2.336730, 48.848083],
            [2.336734, 48.848176],
            [2.336673, 48.848178],
            [2.336683, 48.848362],
            [2.336745, 48.848360],
            [2.336749, 48.848445],
            [2.336688, 48.848447],
            [2.336698, 48.848629],
            [2.336772, 48.848627],
            [2.336801, 48.849101],
            [2.336351, 48.849094],
        ]],
    },
    LandmarkDef {
        id: "pantheon",
        name: "Panthéon",
        lon: 2.3461018,
        lat: 48.8461987,
        heading: 0.0,
        height_m: 90.0,
        model_path: "/models/pantheon/326a97a427361032aae7a2f0759afe11aefcfdce787000116e7209b723d2aa9f/low.glb",
        footprints: &[&[
            [2.345434, 48.846518],
            [2.345267, 48.846183],
            [2.345802, 48.846093],
            [2.345732, 48.845906],
            [2.345834, 48.845856],
            [2.346223, 48.845798],
            [2.346336, 48.845977],
            [2.346508, 48.845940],
            [2.346475, 48.845874],
            [2.346601, 48.845847],
            [2.346642, 48.845927],
            [2.346741, 48.845907],
            [2.346878, 48.846184],
            [2.346779, 48.846205],
            [2.346819, 48.846285],
            [2.346693, 48.846312],
            [2.346660, 48.846248],
            [2.346490, 48.846285],
            [2.346558, 48.846474],
            [2.346456, 48.846523],
            [2.346068, 48.846580],
            [2.345955, 48.846401],
        ]],
    },
    LandmarkDef {
        id: "sacre-coeur",
        name: "Basilique du Sacré-Cœur",
        lon: 2.3430194,
        lat: 48.8867725,
        heading: 0.0,
        height_m: 84.0,
        model_path: "/models/sacre-coeur/1a35c44a722352e4458fbec67a24716db5606e6053f7b3dbfae5bc3cbf9ba8e4/low.glb",
        footprints: &[&[
            [2.342776, 48.886462],
            [2.342711, 48.886473],
            [2.342662, 48.886966],
            [2.342724, 48.887060],
            [2.342880, 48.887125],
            [2.342866, 48.887220],
            [2.343064, 48.887231],
            [2.343072, 48.887138],
            [2.343247, 48.887084],
            [2.343320, 48.887003],
            [2.343394, 48.886505],
            [2.343329, 48.886458],
            [2.343201, 48.886452],
            [2.343193, 48.886372],
            [2.342941, 48.886361],
            [2.342914, 48.886437],
            [2.342787, 48.886428],
        ]],
    },
    LandmarkDef {
        id: "saint-roch",
        name: "Église Saint-Roch",
        lon: 2.3326749,
        lat: 48.8653843,
        heading: 0.0,
        height_m: 30.0,
        model_path: "/models/saint-roch/22baad391ab3336b1a1ae433363d29af5cd52a6de7a9ba77cadfe3604298ba0a/low.glb",
        footprints: &[&[
            [2.332062, 48.865009],
            [2.332290, 48.865276],
            [2.332269, 48.865312],
            [2.332391, 48.865389],
            [2.332347, 48.865418],
            [2.332415, 48.865398],
            [2.332662, 48.865588],
            [2.332700, 48.865682],
            [2.332868, 48.865745],
            [2.333011, 48.865894],
            [2.333173, 48.865879],
            [2.333281, 48.865724],
            [2.333148, 48.865545],
            [2.333104, 48.865569],
            [2.332474, 48.864937],
            [2.332376, 48.864869],
        ]],
    },
    LandmarkDef {
        id: "saint-sulpice",
        name: "Église Saint-Sulpice",
        lon: 2.3348457,
        lat: 48.8509946,
        heading: 0.0,
        height_m: 70.3,
        model_path: "/models/saint-sulpice/8aeafc678890f27ae9e3f2e42fb03bfa7bb3a221ae60a261fb5955623b240f78/low.glb",
        footprints: &[&[
            [2.334013, 48.851185],
            [2.334111, 48.850688],
            [2.334294, 48.850704],
            [2.334288, 48.850737],
            [2.334856, 48.850741],
            [2.335701, 48.850852],
            [2.335676, 48.851136],
            [2.335537, 48.851149],
            [2.335316, 48.851277],
        ]],
    },
    LandmarkDef {
        id: "sainte-chapelle",
        name: "Sainte-Chapelle",
        lon: 2.3450234,
        lat: 48.8553877,
        heading: 0.0,
        height_m: 75.0,
        model_path: "/models/sainte-chapelle/7be1b76467a7f42c41c941399f31bed3d8f8da4e3679c3ad1493bd93547d8240/low.glb",
        footprints: &[&[
            [2.345211, 48.855399],
            [2.345281, 48.855385],
            [2.345289, 48.855313],
            [2.345147, 48.855256],
            [2.344739, 48.855431],
            [2.344861, 48.855539],
        ]],
    },
    LandmarkDef {
        id: "tour-montparnasse",
        name: "Tour Montparnasse",
        lon: 2.3219784,
        lat: 48.8421127,
        heading: 0.0,
        height_m: 210.0,
        model_path: "/models/tour-montparnasse/81f5a6347b52ff6cf26604cd85a8a4dc9f6d4ff7341b81378c3abf39e8dfab10/low.glb",
        footprints: &[&[
            [2.322380, 48.842255],
            [2.322187, 48.842308],
            [2.322110, 48.842402],
            [2.322002, 48.842368],
            [2.321718, 48.842176],
            [2.321579, 48.841969],
            [2.321770, 48.841919],
            [2.321849, 48.841824],
            [2.321956, 48.841856],
            [2.322236, 48.842046],
        ]],
    },
    LandmarkDef {
        id: "tour-saint-jacques",
        name: "Tour Saint-Jacques",
        lon: 2.3489171,
        lat: 48.8579979,
        heading: 0.0,
        height_m: 52.0,
        model_path: "/models/tour-saint-jacques/109bfec6050656a3a1f824a3e26753656379782fdc510aadc9f36ebf96f9ac81/low.glb",
        footprints: &[&[[2.348813, 48.857965], [2.348955, 48.857929], [2.349022, 48.858029], [2.348865, 48.858068]]],
    },
];

fn format_roof_label(shape: &str) -> String {
    let mut out = String::with_capacity(shape.len());
    for (i, ch) in shape.chars().enumerate() {
        match ch {
            '_' | '-' => out.push(' '),
            c if i == 0 => {
                for up in c.to_uppercase() {
                    out.push(up);
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// Finds the first label layer in the top-most symbol stack so 3D buildings and
/// landmarks draw beneath POI, street, and place labels while staying above
/// roads and water.
fn find_label_insertion_layer(style: &Style) -> Option<String> {
    let base_layers: Vec<(&str, &str)> =
        style.layers().map(|layer| (layer.id(), layer.info().name)).filter(|(id, _)| !id.starts_with("lab-")).collect();

    let mut top_symbol = None;
    for &(id, ty) in base_layers.iter().rev() {
        if ty == "symbol" {
            top_symbol = Some(id.to_owned());
        } else if top_symbol.is_some() {
            break;
        }
    }
    top_symbol
}

fn landmark_carveout_multipolygon() -> serde_json::Value {
    let mut polygons = Vec::with_capacity(25);
    for landmark in LANDMARKS {
        for &ring in landmark.footprints {
            if ring.len() < 3 {
                continue;
            }
            let mut closed: Vec<[f64; 2]> = Vec::with_capacity(ring.len() + 1);
            closed.extend_from_slice(ring);
            if let Some(&first) = ring.first() {
                closed.push(first);
            }
            polygons.push(vec![closed]);
        }
    }
    serde_json::json!({
        "type": "MultiPolygon",
        "coordinates": polygons
    })
}

fn roof_shape_expr() -> serde_json::Value {
    serde_json::json!([
        "match",
        ["coalesce", ["get", "roof_shape"], "flat"],
        "gabled",
        "gabled",
        "hipped",
        "hipped",
        ["half_hipped", "half-hipped"],
        "half-hipped",
        "pyramidal",
        "pyramidal",
        "skillion",
        "skillion",
        "gambrel",
        "gambrel",
        "round",
        "round",
        "round_gabled",
        "round_gabled",
        "saltbox",
        "saltbox",
        "double_saltbox",
        "double_saltbox",
        "quadruple_saltbox",
        "quadruple_saltbox",
        "mansard",
        "mansard",
        ["dome", "spherical"],
        "dome",
        "onion",
        "onion",
        ["cone", "conical"],
        "cone",
        "many",
        "many",
        "flat"
    ])
}

fn is_sloped_roof_shapes() -> serde_json::Value {
    serde_json::json!([
        "gabled",
        "hipped",
        "half_hipped",
        "half-hipped",
        "pyramidal",
        "skillion",
        "gambrel",
        "round",
        "round_gabled",
        "saltbox",
        "double_saltbox",
        "quadruple_saltbox",
        "mansard",
        "dome",
        "spherical",
        "onion",
        "cone",
        "conical",
        "many"
    ])
}

fn building_height_expr() -> serde_json::Value {
    serde_json::json!([
        "case",
        ["has", "height"],
        ["to-number", ["get", "height"], 10],
        ["has", "num_floors"],
        ["*", ["to-number", ["get", "num_floors"], 3], 3.5],
        10
    ])
}

fn building_base_expr() -> serde_json::Value {
    serde_json::json!([
        "case",
        ["has", "min_height"],
        ["to-number", ["get", "min_height"], 0],
        ["has", "min_floor"],
        ["*", ["to-number", ["get", "min_floor"], 0], 3.5],
        0
    ])
}

fn building_roof_height_expr() -> serde_json::Value {
    serde_json::json!([
        "case",
        ["has", "roof_height"],
        ["to-number", ["get", "roof_height"], 0],
        ["match", ["coalesce", ["get", "roof_shape"], "flat"], is_sloped_roof_shapes(), 3, 0]
    ])
}

const PARIS_FACADE_COLOR: &str = "#e8e0d2";
const PARIS_SLOPED_ROOF_COLOR: &str = "#727f8d";
const PARIS_FLAT_ROOF_COLOR: &str = "#d6cfc3";

fn building_roof_color_expr() -> serde_json::Value {
    serde_json::json!([
        "match",
        ["coalesce", ["get", "roof_shape"], "flat"],
        is_sloped_roof_shapes(),
        PARIS_SLOPED_ROOF_COLOR,
        PARIS_FLAT_ROOF_COLOR
    ])
}

pub(crate) struct Paris3dProbe {
    viewpoint: String,
    pub(crate) weather: String,
    pub(crate) landmarks: bool,
    building_opacity: f64,
}

impl Default for Paris3dProbe {
    fn default() -> Self {
        Self { viewpoint: "eiffel".to_owned(), weather: "clear".to_owned(), landmarks: true, building_opacity: 1.0 }
    }
}

impl Paris3dProbe {
    fn active_viewpoint(&self) -> &'static Viewpoint {
        VIEWPOINTS.iter().find(|v| v.id == self.viewpoint).unwrap_or(&VIEWPOINTS[0])
    }

    fn overture_source_json() -> String {
        serde_json::json!({
            "type": "vector",
            "url": OVERTURE_BUILDINGS_PMTILES_URL
        })
        .to_string()
    }

    fn landmarks_source_json() -> String {
        let features: Vec<serde_json::Value> = LANDMARKS
            .iter()
            .enumerate()
            .map(|(idx, landmark)| {
                // Open Landmarks exports `X east / Y up / Z south`, whereas
                // `mln-rs-gltf` places glTF `+Z` north (`+X` west) at heading 0.
                // Adding 180 degrees aligns `+X` east and `+Z` south.
                let model_heading = (landmark.heading + 180.0).rem_euclid(360.0);
                serde_json::json!({
                    "type": "Feature",
                    "id": idx + 1,
                    "geometry": { "type": "Point", "coordinates": [landmark.lon, landmark.lat] },
                    "properties": {
                        "id": landmark.id,
                        "name": landmark.name,
                        "height_m": landmark.height_m,
                        "heading": model_heading,
                        "model_url": format!("{OPEN_LANDMARKS_ORIGIN}{}", landmark.model_path)
                    }
                })
            })
            .collect();
        serde_json::json!({
            "type": "geojson",
            "data": { "type": "FeatureCollection", "features": features }
        })
        .to_string()
    }

    /// Filters out underground structures and (when landmarks are enabled) any
    /// building intersecting a 3D landmark footprint.
    ///
    /// Parent `building` features with `has_parts: true` are intentionally kept:
    /// in OSM/Overture, `has_parts` is set even when only a single courtyard
    /// shed or tower is mapped as a `building_part`, so excluding them leaves
    /// whole city blocks empty.
    pub(crate) fn buildings_filter_expr(&self) -> serde_json::Value {
        if self.landmarks {
            serde_json::json!([
                "all",
                ["!", ["boolean", ["get", "is_underground"], false]],
                [">", ["distance", landmark_carveout_multipolygon()], 0]
            ])
        } else {
            serde_json::json!(["!", ["boolean", ["get", "is_underground"], false]])
        }
    }

    pub(crate) fn overture_layer_json(&self, id: &str, source_layer: &str) -> String {
        serde_json::json!({
            "id": id,
            "type": BUILDING_LAYER_TYPE,
            "source": OVERTURE_SOURCE,
            "source-layer": source_layer,
            "minzoom": 13,
            "filter": self.buildings_filter_expr(),
            "layout": {
                "building-roof-shape": roof_shape_expr(),
                "building-roof-orientation": [
                    "match",
                    ["coalesce", ["get", "roof_orientation"], "along"],
                    "across", "across",
                    "along"
                ],
                "building-roof-direction": ["coalesce", ["get", "roof_direction"], -1]
            },
            "paint": {
                "building-height": building_height_expr(),
                "building-base": building_base_expr(),
                "building-roof-height": building_roof_height_expr(),
                "building-color": PARIS_FACADE_COLOR,
                "building-roof-color": building_roof_color_expr(),
                "building-opacity": self.building_opacity,
                "building-vertical-gradient": true
            }
        })
        .to_string()
    }

    pub(crate) fn landmarks_layer_json(&self) -> String {
        serde_json::json!({
            "id": LANDMARKS_LAYER,
            "type": GLTF_LAYER_TYPE,
            "source": LANDMARKS_SOURCE,
            "minzoom": 12,
            "layout": {
                "visibility": if self.landmarks { "visible" } else { "none" },
                "model-url": ["get", "model_url"]
            },
            "paint": {
                "model-heading": ["get", "heading"],
                "model-scale": 1,
                "model-scale-mode": "meters",
                "model-opacity": 1.0,
                "model-occlusion": true
            }
        })
        .to_string()
    }

    pub(crate) fn weather_layer_json(&self) -> String {
        let paint = match self.weather.as_str() {
            "rain" => serde_json::json!({
                "particle-count": 4000,
                "particle-lifetime": [1.4, 2.2],
                "particle-direction": [12, -82],
                "particle-spread": [5, 0],
                "particle-speed": [260, 420],
                "particle-wind": [32, 10],
                "particle-wander": [0, 0.5],
                "particle-blur": 0.15,
                "particle-size": [1.5, 2.5],
                "particle-size-clamp": [1.0, 3.5],
                "particle-stretch": 0.05,
                "particle-color": "rgba(186, 224, 255, 0.78)",
                "particle-fade": [0.1, 0.2],
                "particle-center-thinning": 0.35,
                "particle-opacity": 0.9
            }),
            "snow" => serde_json::json!({
                "particle-count": 3000,
                "particle-lifetime": [6.0, 10.0],
                "particle-direction": [0, -90],
                "particle-spread": [24, 0],
                "particle-speed": [30, 68],
                "particle-wind": [18, 8],
                "particle-wander": [14, 0.32],
                "particle-blur": 0.65,
                "particle-size": [4.5, 8.5],
                "particle-stretch": 0.0,
                "particle-color": "rgba(255, 255, 255, 0.92)",
                "particle-fade": [0.22, 0.25],
                "particle-center-thinning": 0.35,
                "particle-opacity": 0.92
            }),
            _ => serde_json::json!({
                "particle-count": 0,
                "particle-opacity": 0.0
            }),
        };
        serde_json::json!({
            "id": WEATHER_LAYER,
            "type": PARTICLE_VOLUME_LAYER_TYPE,
            "paint": paint
        })
        .to_string()
    }

    fn attach(&self, cx: &ProbeCx<'_>) {
        let overture_src = Self::overture_source_json();
        let landmarks_src = Self::landmarks_source_json();
        let buildings_layer = self.overture_layer_json(OVERTURE_BUILDINGS_LAYER, "building");
        let parts_layer = self.overture_layer_json(OVERTURE_BUILDING_PARTS_LAYER, "building_part");
        let landmarks_layer = self.landmarks_layer_json();
        let weather_layer = self.weather_layer_json();

        log_sent(cx.map().with_core(move |core| {
            if !core.style_document_loaded() {
                return;
            }
            let before_labels = find_label_insertion_layer(core.style());
            let basemap_extrusions: Vec<String> = core
                .style()
                .layers()
                .filter(|layer| layer.info().name == "fill-extrusion" && !layer.id().starts_with("lab-"))
                .map(|layer| layer.id().to_owned())
                .collect();

            let _ = core.edit_loaded_style(|style| {
                for &id in OWNED_LAYERS {
                    let _ = style.apply(Edit::RemoveLayer(id.to_owned()));
                }
                for src in [LANDMARKS_SOURCE, OVERTURE_SOURCE] {
                    let _ = style.apply(Edit::RemoveSource(src.to_owned()));
                }
                for id in &basemap_extrusions {
                    let _ =
                        style.apply(Edit::SetLayerVisibility { layer: id.clone(), visibility: VisibilityType::None });
                }
                Ok(())
            });

            let _ = core.add_source_json(OVERTURE_SOURCE, &overture_src);
            let _ = core.add_source_json(LANDMARKS_SOURCE, &landmarks_src);

            let _ = core.edit_loaded_style(|style| {
                let before = before_labels.as_deref();
                let _ = style.add_layer_json(&buildings_layer, before);
                let _ = style.add_layer_json(&parts_layer, before);
                let _ = style.add_layer_json(&landmarks_layer, before);
                let _ = style.add_layer_json(&weather_layer, None);
                Ok(())
            });
        }));
    }

    fn detach(cx: &ProbeCx<'_>) {
        log_sent(cx.map().with_core(move |core| {
            if !core.style_document_loaded() {
                return;
            }
            let basemap_extrusions: Vec<String> = core
                .style()
                .layers()
                .filter(|layer| layer.info().name == "fill-extrusion" && !layer.id().starts_with("lab-"))
                .map(|layer| layer.id().to_owned())
                .collect();

            let _ = core.edit_loaded_style(|style| {
                for &id in OWNED_LAYERS {
                    let _ = style.apply(Edit::RemoveLayer(id.to_owned()));
                }
                for src in [LANDMARKS_SOURCE, OVERTURE_SOURCE] {
                    let _ = style.apply(Edit::RemoveSource(src.to_owned()));
                }
                for id in &basemap_extrusions {
                    let _ = style
                        .apply(Edit::SetLayerVisibility { layer: id.clone(), visibility: VisibilityType::Visible });
                }
                Ok(())
            });
        }));
    }

    fn move_to_viewpoint(&self, cx: &mut ProbeCx<'_>, mode: CameraUpdateMode) {
        let vp = self.active_viewpoint();
        if let Ok(center) = LatLng::new(vp.lat, vp.lon) {
            cx.camera(CameraUpdate {
                mode,
                camera: CameraOptions {
                    center: Some(center),
                    zoom: Some(vp.zoom),
                    pitch: Some(vp.pitch),
                    bearing: Some(vp.bearing),
                    roll: Some(0.0),
                    ..Default::default()
                },
                animation: AnimationOptions::new(Duration::from_millis(850)),
                phase: GesturePhase::None,
            });
        }
    }

    fn sync_landmarks_toggle(&self, cx: &ProbeCx<'_>) {
        let visibility = if self.landmarks { VisibilityType::Visible } else { VisibilityType::None };
        let filter = self.buildings_filter_expr().to_string();
        log_sent(cx.map().with_core(move |core| {
            if !core.style_document_loaded() {
                return;
            }
            let _ = core.edit_loaded_style(|style| {
                let _ = style.apply(Edit::SetLayerVisibility { layer: LANDMARKS_LAYER.to_owned(), visibility });
                let _ = style.set_layer_property_json(OVERTURE_BUILDINGS_LAYER, "filter", &filter);
                let _ = style.set_layer_property_json(OVERTURE_BUILDING_PARTS_LAYER, "filter", &filter);
                Ok(())
            });
        }));
    }

    fn rebuild_weather_layer(&self, cx: &ProbeCx<'_>) {
        cx.remove_layer(WEATHER_LAYER);
        cx.add_layer_json(&self.weather_layer_json(), None);
    }
}

impl Probe for Paris3dProbe {
    fn meta(&self) -> ProbeMeta {
        ProbeMeta {
            id: "paris-3d",
            title: "3D Paris",
            icon: "building-2",
            description: "3D Paris landmarks, worldwide roofed buildings, and live weather.",
            needs_tap: true,
            owns_style: false,
        }
    }

    fn controls(&self, _host: &HostState) -> Vec<Control> {
        let opacity_pct = format!("{}%", (self.building_opacity * 100.0).round() as u32);
        vec![
            Control::segmented(
                "viewpoint",
                "Viewpoint",
                &self.viewpoint,
                VIEWPOINTS.iter().map(|v| SegmentOption::new(v.id, v.label)).collect(),
            ),
            Control::segmented(
                "weather",
                "Weather",
                &self.weather,
                vec![
                    SegmentOption::new("clear", "Clear"),
                    SegmentOption::new("snow", "Snow"),
                    SegmentOption::new("rain", "Rain"),
                ],
            ),
            Control::switch("landmarks", "Landmarks", self.landmarks),
            Control::slider_display("opacity", "Building opacity", self.building_opacity, 0.25, 1.0, 0.05, opacity_pct),
            Control::stat(
                "attribution",
                "24 Paris landmarks · Open Landmarks (CC-BY-4.0 / ODbL-1.0) · Overture Maps · OpenFreeMap / OSM",
            ),
        ]
    }

    fn activate(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
        self.move_to_viewpoint(cx, CameraUpdateMode::Ease);
    }

    fn on_style_loaded(&mut self, cx: &mut ProbeCx<'_>) {
        self.attach(cx);
    }

    fn on_control(&mut self, id: &str, value: ControlValue, cx: &mut ProbeCx<'_>) {
        match (id, value) {
            ("viewpoint", ControlValue::String(v)) => {
                self.viewpoint = v;
                self.move_to_viewpoint(cx, CameraUpdateMode::Fly);
            }
            ("weather", ControlValue::String(v)) => {
                self.weather = v;
                self.rebuild_weather_layer(cx);
            }
            ("landmarks", ControlValue::Bool(on)) => {
                self.landmarks = on;
                self.sync_landmarks_toggle(cx);
            }
            ("opacity", ControlValue::Number(v)) => {
                self.building_opacity = v.clamp(0.25, 1.0);
                let opacity_json = format!("{:.2}", self.building_opacity);
                cx.set_layer_property(OVERTURE_BUILDINGS_LAYER, "building-opacity", &opacity_json);
                cx.set_layer_property(OVERTURE_BUILDING_PARTS_LAYER, "building-opacity", &opacity_json);
            }
            _ => {}
        }
    }

    fn on_tap(&mut self, tap: TapEvent, cx: &mut ProbeCx<'_>) {
        cx.emit(LabEffect::QueryRenderedFeatures {
            screen: tap.screen,
            layers: Some(vec![
                LANDMARKS_LAYER.to_owned(),
                OVERTURE_BUILDING_PARTS_LAYER.to_owned(),
                OVERTURE_BUILDINGS_LAYER.to_owned(),
            ]),
        });
    }

    fn on_query_result(&mut self, tap: TapEvent, hits: &[QueryHit], cx: &mut ProbeCx<'_>) {
        if let Some(hit) = hits.iter().find(|h| h.layer == LANDMARKS_LAYER) {
            let title = hit.prop("name").unwrap_or("Paris landmark").to_owned();
            let mut rows = Vec::new();
            if let Some(height) = hit.prop("height_m") {
                rows.push(("Height".to_owned(), format!("{height} m")));
            }
            rows.push(("Source".to_owned(), "Open Landmarks".to_owned()));
            rows.push(("License".to_owned(), "CC-BY-4.0 / ODbL-1.0".to_owned()));
            cx.set_popup(Some(MapPopup {
                screen_x: tap.screen.x,
                screen_y: tap.screen.y,
                title,
                subtitle: "3D landmark".to_owned(),
                rows,
            }));
            return;
        }

        if let Some(hit) =
            hits.iter().find(|h| h.layer == OVERTURE_BUILDING_PARTS_LAYER || h.layer == OVERTURE_BUILDINGS_LAYER)
        {
            let default_title = if hit.layer == OVERTURE_BUILDING_PARTS_LAYER { "Building part" } else { "Building" };
            let title = hit.prop("@name").filter(|n| !n.is_empty()).unwrap_or(default_title).to_owned();
            let roof_shape = hit.prop("roof_shape").unwrap_or("flat");
            let roof_label = format_roof_label(roof_shape);
            let mut rows = vec![("Roof shape".to_owned(), roof_label.clone())];
            if let Some(height) = hit.prop("height") {
                rows.push(("Height".to_owned(), format!("{height} m")));
            }
            if let Some(floors) = hit.prop("num_floors") {
                rows.push(("Levels".to_owned(), floors.to_owned()));
            }
            if let Some(roof_height) = hit.prop("roof_height")
                && roof_height != "0"
            {
                rows.push(("Roof rise".to_owned(), format!("{roof_height} m")));
            }
            if let Some(min_height) = hit.prop("min_height")
                && min_height != "0"
            {
                rows.push(("Base height".to_owned(), format!("{min_height} m")));
            }
            cx.set_popup(Some(MapPopup {
                screen_x: tap.screen.x,
                screen_y: tap.screen.y,
                title,
                subtitle: format!("{roof_label} roof · Overture Maps"),
                rows,
            }));
            return;
        }

        cx.set_popup(None);
    }

    fn deactivate(&mut self, cx: &mut ProbeCx<'_>) {
        Self::detach(cx);
    }
}
