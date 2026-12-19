//! Layered demographic CSV ETL: OECD SDMX-CSV primary (`ALFS`/`SNA_TABLE3`,
//! `EAG_NEAC`, `IDD`, `HEALTH_STAT`) with World Bank WDI + UN WPP 2024 fallback.

use std::collections::HashMap;

use sim_data::{CountryProvenance, CountrySeedProfile, CountrySeedTable, DataProvenance, RegimeArchetype};

use crate::error::BakerError;

/// Parsed OECD country overrides keyed by uppercase 3-letter ISO code.
#[derive(Debug, Clone, Default)]
pub struct OecdCountryData {
    pub sector: Option<[f64; 8]>,
    pub employment_status: Option<[f64; 3]>,
    pub education: Option<[f64; 5]>,
    pub wealth: Option<[f64; 5]>,
    pub health: Option<[f64; 5]>,
}

/// Parsed World Bank WDI indicator fallback values keyed by uppercase ISO code.
#[derive(Debug, Clone, Default)]
pub struct WdiCountryData {
    pub agri_share: Option<f64>,
    pub ind_share: Option<f64>,
    pub srv_share: Option<f64>,
    pub unemployment_rate: Option<f64>,
    pub secondary_edu_share: Option<f64>,
    pub tertiary_edu_share: Option<f64>,
    pub gini: Option<f64>,
    pub life_expectancy: Option<f64>,
    pub gdp_per_capita_ppp: Option<f64>,
    pub population_total: Option<u64>,
}

/// Parsed UN WPP 2024 age structure and 2030 target population keyed by uppercase ISO code.
#[derive(Debug, Clone, Default)]
pub struct UnWppCountryData {
    pub target_pop_2030: Option<u64>,
    pub age_bracket: Option<[f64; 5]>,
}

/// Parses a simplified OECD SDMX-CSV (`REF_AREA,DOMAIN,BUCKET,OBS_VALUE`).
pub fn parse_oecd_sdmx_csv(src: &str) -> Result<HashMap<String, OecdCountryData>, BakerError> {
    let mut rdr = csv::ReaderBuilder::new().trim(csv::Trim::All).from_reader(src.as_bytes());
    let headers = rdr.headers()?.clone();
    let idx_iso = col_index(&headers, &["REF_AREA", "COUNTRY", "LOCATION", "ISO_A3"])?;
    let idx_dom = col_index(&headers, &["DOMAIN", "SUBJECT", "MEASURE"])?;
    let idx_bkt = col_index(&headers, &["BUCKET", "INDEX"])?;
    let idx_val = col_index(&headers, &["OBS_VALUE", "VALUE"])?;

    let mut out: HashMap<String, OecdCountryData> = HashMap::new();
    for rec in rdr.records() {
        let r = rec?;
        let iso = r.get(idx_iso).unwrap_or("").to_ascii_uppercase();
        if iso.len() != 3 {
            continue;
        }
        let domain = r.get(idx_dom).unwrap_or("").to_ascii_uppercase();
        let Ok(bucket) = r.get(idx_bkt).unwrap_or("").parse::<usize>() else { continue };
        let Ok(val) = r.get(idx_val).unwrap_or("").parse::<f64>() else { continue };
        if !val.is_finite() || val < 0.0 {
            continue;
        }
        let entry = out.entry(iso).or_default();
        match domain.as_str() {
            "ALFS_SECTOR" | "SNA_TABLE3" if bucket < 8 => {
                entry.sector.get_or_insert([0.0; 8])[bucket] = val;
            }
            "ALFS_EMP" if bucket < 3 => {
                entry.employment_status.get_or_insert([0.0; 3])[bucket] = val;
            }
            "EAG_NEAC" if bucket < 5 => {
                entry.education.get_or_insert([0.0; 5])[bucket] = val;
            }
            "IDD" if bucket < 5 => {
                entry.wealth.get_or_insert([0.0; 5])[bucket] = val;
            }
            "HEALTH_STAT" if bucket < 5 => {
                entry.health.get_or_insert([0.0; 5])[bucket] = val;
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Parses a World Bank WDI indicator CSV (`Country Code,Indicator Code,Value`).
pub fn parse_wdi_csv(src: &str) -> Result<HashMap<String, WdiCountryData>, BakerError> {
    let mut rdr = csv::ReaderBuilder::new().trim(csv::Trim::All).from_reader(src.as_bytes());
    let headers = rdr.headers()?.clone();
    let idx_iso = col_index(&headers, &["Country Code", "ISO_A3"])?;
    let idx_ind = col_index(&headers, &["Indicator Code", "INDICATOR"])?;
    let idx_val = col_index(&headers, &["Value", "OBS_VALUE"])?;

    let mut out: HashMap<String, WdiCountryData> = HashMap::new();
    for rec in rdr.records() {
        let r = rec?;
        let iso = r.get(idx_iso).unwrap_or("").to_ascii_uppercase();
        if iso.len() != 3 {
            continue;
        }
        let ind = r.get(idx_ind).unwrap_or("");
        let Ok(val) = r.get(idx_val).unwrap_or("").parse::<f64>() else { continue };
        if !val.is_finite() {
            continue;
        }
        let e = out.entry(iso).or_default();
        match ind {
            "SL.AGR.EMPL.ZS" => e.agri_share = Some((val / 100.0).clamp(0.0, 1.0)),
            "SL.IND.EMPL.ZS" => e.ind_share = Some((val / 100.0).clamp(0.0, 1.0)),
            "SL.SRV.EMPL.ZS" => e.srv_share = Some((val / 100.0).clamp(0.0, 1.0)),
            "SL.UEM.TOTL.ZS" => e.unemployment_rate = Some((val / 100.0).clamp(0.0, 0.5)),
            "SE.SEC.CUAT.UP.ZS" => e.secondary_edu_share = Some((val / 100.0).clamp(0.0, 1.0)),
            "SE.TER.CUAT.BA.ZS" => e.tertiary_edu_share = Some((val / 100.0).clamp(0.0, 1.0)),
            "SI.POV.GINI" => e.gini = Some(val.clamp(15.0, 70.0)),
            "SP.DYN.LE00.IN" => e.life_expectancy = Some(val.clamp(40.0, 92.0)),
            "NY.GDP.PCAP.PP.CD" => e.gdp_per_capita_ppp = Some(val.max(500.0)),
            "SP.POP.TOTL" if val >= 0.0 => e.population_total = Some(val.round() as u64),
            _ => {}
        }
    }
    Ok(out)
}

/// Parses a UN WPP 2024 CSV (`ISO3,POP_2030,AGE_0_17,AGE_18_29,AGE_30_44,AGE_45_64,AGE_65P`).
pub fn parse_un_wpp_csv(src: &str) -> Result<HashMap<String, UnWppCountryData>, BakerError> {
    let mut rdr = csv::ReaderBuilder::new().trim(csv::Trim::All).from_reader(src.as_bytes());
    let headers = rdr.headers()?.clone();
    let idx_iso = col_index(&headers, &["ISO3", "ISO_A3"])?;
    let idx_pop = col_index(&headers, &["POP_2030", "PopTotal"])?;
    let age_cols = ["AGE_0_17", "AGE_18_29", "AGE_30_44", "AGE_45_64", "AGE_65P"];
    let idx_ages: Vec<Option<usize>> = age_cols
        .iter()
        .map(|name| headers.iter().position(|h| h.eq_ignore_ascii_case(name)))
        .collect();

    let mut out = HashMap::new();
    for rec in rdr.records() {
        let r = rec?;
        let iso = r.get(idx_iso).unwrap_or("").to_ascii_uppercase();
        if iso.len() != 3 {
            continue;
        }
        let target_pop_2030 = r.get(idx_pop).and_then(|v| v.parse::<u64>().ok());
        let mut ages = [0.0_f64; 5];
        let mut has_ages = true;
        for (i, &col_opt) in idx_ages.iter().enumerate() {
            if let Some(ci) = col_opt
                && let Ok(v) = r.get(ci).unwrap_or("").parse::<f64>()
                && v.is_finite()
                && v >= 0.0
            {
                ages[i] = v;
            } else {
                has_ages = false;
            }
        }
        let age_bracket = (has_ages && ages.iter().sum::<f64>() > 0.0).then(|| normalize_arr(ages));
        out.insert(iso, UnWppCountryData { target_pop_2030, age_bracket });
    }
    Ok(out)
}

/// Builds a unified `CountrySeedTable` enforcing strict OECD -> WDI/WPP -> Regional fallback order.
pub fn build_country_seed_table(
    countries: &[(String, String)],
    oecd: &HashMap<String, OecdCountryData>,
    wdi: &HashMap<String, WdiCountryData>,
    wpp: &HashMap<String, UnWppCountryData>,
) -> CountrySeedTable {
    let mut rows = Vec::with_capacity(countries.len());
    for (iso, name) in countries {
        let o = oecd.get(iso);
        let w = wdi.get(iso);
        let u = wpp.get(iso);

        let (sector, emp, labor_prov) = resolve_labor(o, w);
        let (education, edu_prov) = resolve_education(o, w);
        let (wealth, wealth_prov) = resolve_wealth(o, w);
        let (health, health_prov) = resolve_health(o, w);
        let (age_bracket, target_pop_2030, age_prov) = resolve_age_and_pop(iso, u, w);
        let gdp = w.and_then(|x| x.gdp_per_capita_ppp).unwrap_or(18_000.0);
        let qual = derive_qualification(&education, gdp);

        let mut iso_a3 = [b'X'; 3];
        let iso_bytes = iso.as_bytes();
        let copy_len = iso_bytes.len().min(3);
        iso_a3[..copy_len].copy_from_slice(&iso_bytes[..copy_len]);
        rows.push(CountrySeedProfile {
            iso_a3,
            name: name.clone(),
            regime_archetype: RegimeArchetype::Democracy,
            gdp_per_capita_ppp: gdp,
            target_pop_2030,
            employment_status: emp,
            sector,
            qualification: qual,
            education,
            wealth,
            civic_attitude: [0.04, 0.14, 0.32, 0.36, 0.14],
            health,
            age_bracket,
            legal_status: [0.0, 0.03, 0.02, 0.07, 0.88],
            cultural_integration: [0.08, 0.20, 0.72],
            provenance: CountryProvenance {
                labor_sector: labor_prov,
                education: edu_prov,
                wealth: wealth_prov,
                health: health_prov,
                age_and_pop: age_prov,
            },
        });
    }
    CountrySeedTable { countries: rows }
}

fn resolve_labor(
    o: Option<&OecdCountryData>,
    w: Option<&WdiCountryData>,
) -> ([f64; 8], [f64; 3], DataProvenance) {
    if let Some(data) = o
        && let Some(sec) = data.sector
        && sec.iter().sum::<f64>() > 0.0
    {
        let emp = data.employment_status.filter(|e| e.iter().sum::<f64>() > 0.0)
            .map_or([0.05, 0.56, 0.39], normalize_arr);
        return (normalize_arr(sec), emp, DataProvenance::OecdSdmx);
    }
    if let Some(data) = w
        && let (Some(agr), Some(ind), Some(srv)) = (data.agri_share, data.ind_share, data.srv_share)
    {
        let unemp = data.unemployment_rate.unwrap_or(0.06);
        let emp = normalize_arr([unemp * 0.6, 0.6 * (1.0 - unemp), 0.4]);
        let sec = normalize_arr([agr, ind * 0.15, ind * 0.85, srv * 0.20, srv * 0.32, srv * 0.30, srv * 0.10, srv * 0.08]);
        return (sec, emp, DataProvenance::WorldBankWdi);
    }
    ([0.18, 0.06, 0.22, 0.10, 0.16, 0.16, 0.07, 0.05], [0.06, 0.54, 0.40], DataProvenance::RegionalArchetype)
}

fn resolve_education(
    o: Option<&OecdCountryData>,
    w: Option<&WdiCountryData>,
) -> ([f64; 5], DataProvenance) {
    if let Some(edu) = o.and_then(|d| d.education).filter(|e| e.iter().sum::<f64>() > 0.0) {
        return (normalize_arr(edu), DataProvenance::OecdSdmx);
    }
    if let Some(data) = w
        && let Some(ter) = data.tertiary_edu_share
    {
        let sec = data.secondary_edu_share.unwrap_or(0.45);
        let rem = (1.0 - sec - ter).max(0.02);
        return (normalize_arr([rem * 0.35, rem * 0.65, sec, ter * 0.80, ter * 0.20]), DataProvenance::WorldBankWdi);
    }
    ([0.08, 0.24, 0.42, 0.21, 0.05], DataProvenance::RegionalArchetype)
}

fn resolve_wealth(
    o: Option<&OecdCountryData>,
    w: Option<&WdiCountryData>,
) -> ([f64; 5], DataProvenance) {
    if let Some(wl) = o.and_then(|d| d.wealth).filter(|e| e.iter().sum::<f64>() > 0.0) {
        return (normalize_arr(wl), DataProvenance::OecdSdmx);
    }
    if let Some(gini) = w.and_then(|d| d.gini) {
        let spread = ((gini - 25.0) / 40.0).clamp(0.0, 1.0);
        return (
            normalize_arr([0.04 + 0.18 * spread, 0.20 + 0.08 * spread, 0.48 - 0.22 * spread, 0.22 - 0.06 * spread, 0.06 + 0.02 * spread]),
            DataProvenance::WorldBankWdi,
        );
    }
    ([0.12, 0.26, 0.40, 0.17, 0.05], DataProvenance::RegionalArchetype)
}

fn resolve_health(
    o: Option<&OecdCountryData>,
    w: Option<&WdiCountryData>,
) -> ([f64; 5], DataProvenance) {
    if let Some(h) = o.and_then(|d| d.health).filter(|e| e.iter().sum::<f64>() > 0.0) {
        return (normalize_arr(h), DataProvenance::OecdSdmx);
    }
    if let Some(le) = w.and_then(|d| d.life_expectancy) {
        let t = ((le - 55.0) / 30.0).clamp(0.0, 1.0);
        return (
            normalize_arr([0.06 - 0.04 * t, 0.20 - 0.12 * t, 0.40 - 0.14 * t, 0.28 + 0.20 * t, 0.06 + 0.10 * t]),
            DataProvenance::WorldBankWdi,
        );
    }
    ([0.04, 0.12, 0.34, 0.40, 0.10], DataProvenance::RegionalArchetype)
}

const UNINHABITED_ISOS: &[&str] = &["ATA", "ATF", "SGS", "BVT", "HMD", "UMI", "IOT"];

fn resolve_age_and_pop(
    iso: &str,
    u: Option<&UnWppCountryData>,
    w: Option<&WdiCountryData>,
) -> ([f64; 5], u64, DataProvenance) {
    if UNINHABITED_ISOS.contains(&iso) {
        return ([0.25, 0.19, 0.22, 0.21, 0.13], 0, DataProvenance::RegionalArchetype);
    }
    if let Some(data) = u
        && let Some(pop) = data.target_pop_2030
    {
        let ages = data.age_bracket.unwrap_or([0.25, 0.19, 0.22, 0.21, 0.13]);
        return (ages, pop, DataProvenance::UnWpp2024);
    }
    if let Some(pop) = w.and_then(|d| d.population_total) {
        return ([0.25, 0.19, 0.22, 0.21, 0.13], pop, DataProvenance::WorldBankWdi);
    }
    ([0.25, 0.19, 0.22, 0.21, 0.13], 100_000, DataProvenance::RegionalArchetype)
}

fn derive_qualification(edu: &[f64; 5], gdp_ppp: f64) -> [f64; 5] {
    let dev = ((gdp_ppp - 5_000.0) / 55_000.0).clamp(0.0, 1.0);
    normalize_arr([
        edu[0] + edu[1] * (0.7 - 0.2 * dev),
        edu[1] * (0.3 + 0.2 * dev) + edu[2] * 0.55,
        edu[2] * 0.45 + edu[3] * 0.35,
        edu[3] * 0.65 + edu[4] * 0.55,
        edu[4] * 0.45 + 0.01 * dev,
    ])
}

fn normalize_arr<const N: usize>(mut arr: [f64; N]) -> [f64; N] {
    let sum: f64 = arr.iter().copied().sum();
    if sum <= 0.0 {
        return arr;
    }
    for v in &mut arr {
        *v /= sum;
    }
    arr
}

fn col_index(headers: &csv::StringRecord, candidates: &[&str]) -> Result<usize, BakerError> {
    for name in candidates {
        if let Some(idx) = headers.iter().position(|h| h.eq_ignore_ascii_case(name)) {
            return Ok(idx);
        }
    }
    Err(BakerError::WorldBake(format!(
        "CSV missing expected column (any of {candidates:?})"
    )))
}
