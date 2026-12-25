//! Built-in synthetic datasets, generated deterministically.

use stataxis_core::{t, tf};
use crate::convert::from_table;
use polars::prelude::DataFrame;
use serde::Serialize;
use stataxis_core::rng::{open_uniform, seeded_rng, shuffle, StatRng};
use stataxis_core::table::{epoch_ms, Column, ColumnData, Table};
use stataxis_core::{Result, StatError, DEFAULT_SEED};
use stataxis_stats::dist::norm_quantile;
use std::f64::consts::TAU;

#[derive(Debug, Clone, Serialize)]
pub struct SampleInfo {
    pub name: &'static str,
    pub title: &'static str,
    pub description: &'static str,
}

pub const SAMPLES: [SampleInfo; 15] = [
    SampleInfo {
        name: "ventas_retail",
        title: t!("Ventas retail"),
        description: t!("Ventas mensuales por región y categoría: regresión, ANOVA y previsión."),
    },
    SampleInfo {
        name: "ensayo_clinico_ab",
        title: t!("Ensayo clínico A/B"),
        description: t!("Control y tratamiento con atípicos, asimetría y varianzas distintas: contrastes y supuestos."),
    },
    SampleInfo {
        name: "demanda_estacional",
        title: t!("Demanda estacional"),
        description: t!("Tres años de demanda diaria con tendencia, doble estacionalidad y picos: series temporales."),
    },
    SampleInfo {
        name: "economia_trimestral",
        title: t!("Economía trimestral"),
        description: t!("Cuarenta años de PIB, consumo, inversión y tipo de interés de un país simulado: contrastes de la regresión, Granger, cointegración y VAR."),
    },
    SampleInfo {
        name: "dcf_proyecto_industrial",
        title: t!("Proyecto industrial (DCF)"),
        description: t!("Histórico mensual de precio, volumen y costes para alimentar un modelo VAN/TIR."),
    },
    SampleInfo {
        name: "activos_cartera",
        title: t!("Activos de cartera"),
        description: t!("Rentabilidades diarias de seis activos con volatilidad agrupada: Markowitz y GARCH."),
    },
    SampleInfo {
        name: "experimento_monedas",
        title: t!("Experimento de las monedas"),
        description: t!("Diseño factorial completo de 72 lanzamientos con cinco factores, una interacción y dos anómalos: ANOVA y condiciones óptimas."),
    },
    SampleInfo {
        name: "proceso_ejes",
        title: t!("Mecanizado de ejes"),
        description: t!("Treinta muestras de cinco cajas con el diámetro y la longitud de un eje y las piezas defectuosas: cartas de control y capacidad."),
    },
    SampleInfo {
        name: "reaccion_quimica",
        title: t!("Reacción química"),
        description: t!("Diseño central compuesto con tiempo, temperatura y catalizador, y dos respuestas: superficie de respuesta y deseabilidad."),
    },
    SampleInfo {
        name: "mezcla_adhesivo",
        title: t!("Mezcla de un adhesivo"),
        description: t!("Proporciones de tres componentes con dos repeticiones y su resistencia: diseño de mezclas."),
    },
    SampleInfo {
        name: "vida_rodamientos",
        title: t!("Vida de rodamientos"),
        description: t!("Horas hasta el fallo de dos proveedores, con ensayos que terminaron sin fallo: Weibull y supervivencia."),
    },
    SampleInfo {
        name: "seguimiento_pacientes",
        title: t!("Seguimiento de pacientes"),
        description: t!("Meses hasta la recaída de 260 pacientes con censura, tratamiento, edad, estadio y un marcador; el efecto de la cirugía cambia con el tiempo: regresión de Cox."),
    },
    SampleInfo {
        name: "ensayo_acelerado",
        title: t!("Ensayo de vida acelerado"),
        description: t!("Aislantes sometidos a tres temperaturas y tres tensiones con inspecciones cada 100 horas, así que cada fallo solo se conoce entre dos límites: Arrhenius y potencia inversa."),
    },
    SampleInfo {
        name: "rehabilitacion",
        title: t!("Programa de rehabilitación"),
        description: t!("Dolor y movilidad de 60 pacientes en tres visitas, una escala de cinco ítems, la valoración de tres radiólogos y una medida con dos anotaciones erróneas: Friedman, McNemar, Cochran, kappa, alfa de Cronbach y anómalos."),
    },
    SampleInfo {
        name: "encuesta_clientes",
        title: t!("Encuesta a clientes"),
        description: t!("Nueve preguntas valoradas de 1 a 7, el canal, la edad y el gasto de tres segmentos: análisis factorial, discriminante, correspondencias y PLS."),
    },
];

fn z(r: &mut StatRng) -> f64 {
    norm_quantile(open_uniform(r))
}

fn round(v: f64, decimals: i32) -> f64 {
    let k = 10f64.powi(decimals);
    (v * k).round() / k
}

fn date(name: &str, ms: Vec<i64>) -> Column {
    Column {
        name: name.into(),
        data: ColumnData::Datetime(ms.into_iter().map(Some).collect()),
    }
}

fn text(name: &str, v: &[&str]) -> Column {
    Column::text(name, &v.iter().map(|s| Some(*s)).collect::<Vec<_>>())
}

pub fn generate(name: &str, seed: Option<u64>) -> Result<DataFrame> {
    let seed = seed.unwrap_or(DEFAULT_SEED);
    let table = match name {
        "ventas_retail" => retail(&mut seeded_rng(seed, 1)),
        "ensayo_clinico_ab" => trial(&mut seeded_rng(seed, 2)),
        "demanda_estacional" => demand(&mut seeded_rng(seed, 3)),
        "dcf_proyecto_industrial" => project(&mut seeded_rng(seed, 4)),
        "activos_cartera" => assets(&mut seeded_rng(seed, 5)),
        "experimento_monedas" => coins(&mut seeded_rng(seed, 9)),
        "proceso_ejes" => shafts(&mut seeded_rng(seed, 11)),
        "reaccion_quimica" => reaction(&mut seeded_rng(seed, 13)),
        "mezcla_adhesivo" => adhesive(&mut seeded_rng(seed, 14)),
        "vida_rodamientos" => bearings(&mut seeded_rng(seed, 12)),
        "seguimiento_pacientes" => patients(&mut seeded_rng(seed, 17)),
        "ensayo_acelerado" => stress(&mut seeded_rng(seed, 18)),
        "rehabilitacion" => rehabilitation(&mut seeded_rng(seed, 19)),
        "economia_trimestral" => economy(&mut seeded_rng(seed, 16)),
        "encuesta_clientes" => survey(&mut seeded_rng(seed, 13)),
        _ => return Err(StatError::NotFound(tf!("el conjunto de ejemplo «{}»", name))),
    };
    from_table(&table)
}

/// A process that drifts for two samples and recovers.
fn shafts(r: &mut StatRng) -> Table {
    let mut c: [Vec<f64>; 6] = Default::default();
    for i in 0..150 {
        let sample = i / 5 + 1;
        let shift = if (23..=24).contains(&sample) { 0.022 } else { 0.0 };
        let d = 0.01 * z(r);
        let defects = (0..100).filter(|_| open_uniform(r) < if shift > 0.0 { 0.07 } else { 0.025 }).count();
        for (c, v) in c.iter_mut().zip([f64::from(i + 1), f64::from(sample), round(25.0 + shift + d, 3), round(120.0 + 1.5 * d + 0.04 * z(r), 2), 100.0, defects as f64]) {
            c.push(v);
        }
    }
    let names = ["caja", "muestra", "diametro", "longitud", "revisadas", "defectuosas"];
    Table::new(names.iter().zip(c).map(|(n, c)| Column::numeric(*n, c)).collect())
}

/// Central composite design: the best yield is not the cheapest reaction.
fn reaction(r: &mut StatRng) -> Table {
    let a = 8f64.powf(0.25);
    let mut runs: Vec<[f64; 3]> = (0..8).map(|i| [0, 1, 2].map(|j| if i >> j & 1 == 1 { 1.0 } else { -1.0 })).collect();
    for j in 0..3 {
        for s in [-a, a] {
            let mut x = [0.0; 3];
            x[j] = s;
            runs.push(x);
        }
    }
    runs.extend([[0.0; 3]; 6]);
    shuffle(&mut runs, r);
    let mut c: [Vec<f64>; 6] = Default::default();
    for (i, [t, h, k]) in runs.into_iter().enumerate() {
        let output = 84.0 + 2.6 * t + 3.4 * h + 1.1 * k - 2.2 * t * t - 2.9 * h * h - 1.3 * k * k - 1.6 * t * h + 0.55 * z(r);
        let dirt = 2.1 + 0.28 * t + 0.52 * h + 0.16 * k + 0.14 * h * h + 0.12 * t * h + 0.06 * z(r);
        for (c, v) in c.iter_mut().zip([round(45.0 + 10.0 * t, 1), round(75.0 + 8.0 * h, 1), round(1.5 + 0.3 * k, 2), i as f64 + 1.0, round(output, 1), round(dirt, 2)]) {
            c.push(v);
        }
    }
    let names = ["tiempo_min", "temperatura", "catalizador", "orden", "rendimiento", "impurezas"];
    Table::new(names.iter().zip(c).map(|(n, c)| Column::numeric(*n, c)).collect())
}

/// Simplex design with interior points, each blend made twice.
fn adhesive(r: &mut StatRng) -> Table {
    let mut runs: Vec<[f64; 3]> = vec![[100.0, 0.0, 0.0], [0.0, 100.0, 0.0], [0.0, 0.0, 100.0], [50.0, 50.0, 0.0], [50.0, 0.0, 50.0], [0.0, 50.0, 50.0], [34.0, 33.0, 33.0], [66.0, 17.0, 17.0], [17.0, 66.0, 17.0], [17.0, 17.0, 66.0]];
    runs.extend(runs.clone());
    shuffle(&mut runs, r);
    let mut c: [Vec<f64>; 5] = Default::default();
    for (i, [a, b, d]) in runs.into_iter().enumerate() {
        let (x, y, w) = (a / 100.0, b / 100.0, d / 100.0);
        let strength = 11.5 * x + 9.0 * y + 14.0 * w + 18.0 * x * y + 9.5 * x * w - 7.0 * y * w + 0.5 * z(r);
        for (c, v) in c.iter_mut().zip([a, b, d, i as f64 + 1.0, round(strength, 2)]) {
            c.push(v);
        }
    }
    let names = ["resina", "endurecedor", "carga", "orden", "resistencia"];
    Table::new(names.iter().zip(c).map(|(n, c)| Column::numeric(*n, c)).collect())
}

/// Weibull lives of two suppliers in a test that stops at 2000 hours.
fn bearings(r: &mut StatRng) -> Table {
    let (mut supplier, mut hours, mut state, mut load) = (vec![], vec![], vec![], vec![]);
    for i in 0..80 {
        let b = i % 2 == 1;
        let kn = [8.0, 10.0, 12.0][(i / 2) % 3];
        let scale = if b { 1900.0 } else { 1350.0 } * (10.0f64 / kn).powf(0.8);
        let life = scale * (-open_uniform(r).ln()).powf(1.0 / if b { 2.4 } else { 1.7 });
        supplier.push(if b { "B" } else { "A" });
        hours.push(round(life.min(2000.0), 0).max(1.0));
        state.push(if life > 2000.0 { "sin fallo" } else { "fallo" });
        load.push(kn);
    }
    Table::new(vec![text("proveedor", &supplier), Column::numeric("horas", hours), text("estado", &state), Column::numeric("carga_kn", load)])
}

/// Relapses under two treatments. Surgery raises the risk at first and lowers
/// it later, so its hazard is not proportional.
fn patients(r: &mut StatRng) -> Table {
    let stages = ["I", "II", "III"];
    let (mut id, mut arm, mut age, mut stage, mut marker, mut surgery, mut months, mut state) = (vec![], vec![], vec![], vec![], vec![], vec![], vec![], vec![]);
    for i in 0..260 {
        let treated = i % 2 == 1;
        let a = round((61.0 + 10.0 * z(r)).clamp(28.0, 88.0), 0);
        let s = match open_uniform(r) {
            u if u < 0.4 => 0,
            u if u < 0.75 => 1,
            _ => 2,
        };
        let m = round(2.0 + 0.8 * z(r), 2);
        let cut = open_uniform(r) < 0.45;
        let risk = 0.03 * (a - 61.0) + [0.0, 0.45, 1.0][s] + 0.35 * (m - 2.0) - if treated { 0.6 } else { 0.0 };
        // Weibull with another shape after surgery.
        let (scale, shape) = if cut { (34.0, 0.75) } else { (30.0, 1.7) };
        let life: f64 = scale * (-open_uniform(r).ln() / risk.exp()).powf(1.0 / shape);
        // Recruitment lasts two years and the study five.
        let end = 60.0 - 24.0 * open_uniform(r);
        let lost = -90.0 * open_uniform(r).ln();
        let seen = life.min(end).min(lost);
        id.push(f64::from(i + 1));
        arm.push(if treated { "nuevo" } else { "control" });
        age.push(a);
        stage.push(stages[s]);
        marker.push(m);
        surgery.push(if cut { "sí" } else { "no" });
        months.push(round(seen, 1).max(0.1));
        state.push(if life <= seen { "recaída" } else { "censura" });
    }
    Table::new(vec![
        Column::numeric("paciente", id),
        text("tratamiento", &arm),
        Column::numeric("edad", age),
        text("estadio", &stage),
        Column::numeric("marcador", marker),
        text("cirugia", &surgery),
        Column::numeric("meses", months),
        text("estado", &state),
    ])
}

/// Three visits of the same patients, a scale with its last item worded the
/// other way round, three raters of one X-ray and a strength with two slips.
fn rehabilitation(r: &mut StatRng) -> Table {
    let grades = ["leve", "moderado", "grave"];
    let (mut id, mut strength) = (vec![], vec![]);
    let (mut pain, mut walks, mut items, mut raters) = (vec![vec![]; 3], vec![vec![]; 3], vec![vec![]; 5], vec![vec![]; 3]);
    for i in 0..60 {
        id.push(f64::from(i + 1));
        let own = z(r);
        for (v, drop) in pain.iter_mut().zip([0.0, 1.1, 2.0]) {
            v.push(round((6.2 + 1.2 * own - drop + 1.1 * z(r)).clamp(0.0, 10.0), 0));
        }
        for (v, gain) in walks.iter_mut().zip([-0.4, 0.5, 0.8]) {
            v.push(if gain - 0.7 * own + 0.8 * z(r) > 0.0 { "sí" } else { "no" });
        }
        let mood = z(r);
        for (k, v) in items.iter_mut().enumerate() {
            let x = 4.0 + if k == 4 { -1.0 } else { 1.0 } * mood + [0.8, 0.9, 0.8, 1.0, 1.1][k] * z(r);
            v.push(round(x.clamp(1.0, 7.0), 0));
        }
        let damage = 1.0 + 0.9 * z(r);
        for (v, lean) in raters.iter_mut().zip([0.0, 0.1, 0.35]) {
            v.push(grades[(damage + lean + 0.35 * z(r)).round().clamp(0.0, 2.0) as usize]);
        }
        let s = round(31.0 + 3.6 * z(r), 1);
        // A decimal point in the wrong place and another unit.
        strength.push(match i {
            22 => round(s * 2.0, 1),
            47 => round(s * 2.2, 1),
            _ => s,
        });
    }
    let mut columns = vec![Column::numeric("paciente", id)];
    let visits = ["inicio", "mes1", "mes3"];
    columns.extend(pain.into_iter().zip(visits).map(|(v, n)| Column::numeric(format!("dolor_{n}"), v)));
    columns.extend(walks.iter().zip(visits).map(|(v, n)| text(&format!("camina_{n}"), v)));
    columns.extend(items.into_iter().enumerate().map(|(k, v)| Column::numeric(format!("item_{}", k + 1), v)));
    columns.extend(raters.iter().zip(["a", "b", "c"]).map(|(v, n)| text(&format!("radiologo_{n}"), v)));
    columns.push(Column::numeric("fuerza_kg", strength));
    Table::new(columns)
}

/// Weibull lives with an activation energy of 0.65 eV and an inverse power of
/// 2.5, looked at every 100 hours during 3000.
fn stress(r: &mut StatRng) -> Table {
    let (mut kelvin, mut volts, mut from, mut to) = (vec![], vec![], vec![], vec![]);
    for i in 0..108 {
        let (c, v) = ([85.0, 105.0, 125.0][i % 3], [200.0, 250.0, 300.0][(i / 3) % 3]);
        let speed = 0.65 / 8.617_333_262e-5 * (1.0 / (c + 273.15) - 1.0 / 378.15) - 2.5 * (v / 250.0f64).ln();
        let life = 900.0 * speed.exp() * (-open_uniform(r).ln()).powf(1.0 / 2.2);
        let last = (life / 100.0).floor() * 100.0;
        kelvin.push(c);
        volts.push(v);
        // Failed before the first inspection, between two or not at all.
        from.push(if last < 100.0 { f64::NAN } else { last.min(3000.0) });
        to.push(if last >= 3000.0 { f64::NAN } else { last + 100.0 });
    }
    Table::new(vec![Column::numeric("temperatura", kelvin), Column::numeric("tension", volts), Column::numeric("desde", from), Column::numeric("hasta", to)])
}

/// Three opinions behind nine questions, which also separate the segments.
fn survey(r: &mut StatRng) -> Table {
    const ASKED: [(&str, usize, f64); 9] = [("precio_justo", 0, 1.1), ("ofertas", 0, 0.9), ("compensa", 0, 1.0), ("calidad", 1, 1.1), ("durabilidad", 1, 0.95), ("diseno", 1, 0.8), ("amabilidad", 2, 1.05), ("rapidez", 2, 0.85), ("soluciones", 2, 1.0)];
    let segments = [("Básico", [0.9, -0.6, -0.1]), ("Familiar", [0.1, 0.2, 0.5]), ("Premium", [-0.8, 0.9, 0.2])];
    let ages = ["18-34", "35-54", "55 o más"];
    // Share of web, app and shop at each age.
    let channels = [[0.35, 0.85], [0.45, 0.7], [0.2, 0.28]];
    let (mut segment, mut age, mut channel) = (vec![], vec![], vec![]);
    let mut asked: Vec<Vec<f64>> = vec![vec![]; 9];
    let (mut spent, mut visits, mut recommends) = (vec![], vec![], vec![]);
    for i in 0..240 {
        let (name, center) = segments[i % 3];
        let u = open_uniform(r);
        let a = [[0.45, 0.8], [0.25, 0.75], [0.15, 0.55]][i % 3].iter().filter(|c| u > **c).count();
        let u = open_uniform(r);
        let c = channels[a].iter().filter(|c| u > **c).count();
        let opinion = center.map(|m| m + 0.85 * z(r));
        for ((_, k, weight), v) in ASKED.iter().zip(&mut asked) {
            v.push((4.3 + weight * opinion[*k] + 0.75 * z(r)).round().clamp(1.0, 7.0));
        }
        segment.push(name);
        age.push(ages[a]);
        channel.push(["Web", "App", "Tienda"][c]);
        spent.push(round((420.0 + 45.0 * opinion[0] + 130.0 * opinion[1] + 60.0 * opinion[2] + 70.0 * z(r)).max(20.0), 2));
        visits.push((4.0 + 0.9 * opinion[0] + 0.8 * opinion[2] + 1.2 * z(r)).round().max(0.0));
        recommends.push((6.6 + 0.5 * opinion[0] + 0.8 * opinion[1] + 1.0 * opinion[2] + 0.8 * z(r)).round().clamp(0.0, 10.0));
    }
    let mut cols = vec![text("segmento", &segment), text("edad", &age), text("canal", &channel)];
    cols.extend(ASKED.iter().zip(asked).map(|((n, _, _), v)| Column::numeric(*n, v)));
    cols.extend([Column::numeric("visitas_mes", visits), Column::numeric("recomendacion", recommends), Column::numeric("gasto_anual", spent)]);
    Table::new(cols)
}

/// Consumption follows output in the long run, interest rates slow output
/// and investment down, and from 2008 on households save more.
fn economy(r: &mut StatRng) -> Table {
    let (mut days, mut output, mut consumption, mut investment, mut rate) = (vec![], vec![], vec![], vec![], vec![]);
    let (mut y, mut c, mut i, mut k) = (420.0f64.ln(), 255.0f64.ln(), 84.0f64.ln(), 6.0);
    let (mut dy, mut dc, mut di) = (0.0055, 0.0055, 0.0055);
    for q in 0..160i64 {
        let late = q >= 112;
        // Households keep their consumption at a fixed share of output.
        let gap = c - y + if late { 0.512 } else { 0.5 };
        let shock = 0.0050 * z(r);
        let slow = 0.0009 * (k - if late { 1.5 } else { 5.0 });
        let ny = 0.0032 + 0.25 * dy + 0.2 * dc - slow + shock;
        let nc = 0.0040 + 0.3 * dy - 0.3 * gap + 0.35 * shock + 0.0034 * z(r);
        let ni = -0.0030 + 1.3 * dy + 0.15 * di - 2.2 * slow + 1.6 * shock - 0.05 * (i - y + 1.6) + 0.011 * z(r);
        k = (0.9 * k + 0.1 * if late { 1.5 } else { 5.0 } + 28.0 * (dy - 0.0055) + 0.32 * z(r)).max(0.05);
        (dy, dc, di) = (ny, nc, ni);
        y += dy;
        c += dc;
        i += di;
        days.push(epoch_ms(1980 + q / 4, 3 * (q % 4) + 1, 1));
        output.push(round(y.exp(), 1));
        consumption.push(round(c.exp(), 1));
        investment.push(round(i.exp(), 1));
        rate.push(round(k, 2));
    }
    Table::new(vec![
        date("fecha", days),
        Column::numeric("pib", output),
        Column::numeric("consumo", consumption),
        Column::numeric("inversion", investment),
        Column::numeric("tipo_interes", rate),
    ])
}

fn retail(r: &mut StatRng) -> Table {
    let regions = [("Norte", 1.0), ("Sur", 0.82), ("Este", 1.12), ("Oeste", 0.94), ("Centro", 1.3)];
    let categories = [("Hogar", 42.0, 1.0), ("Moda", 35.0, 1.25), ("Electrónica", 180.0, 0.45), ("Alimentación", 12.0, 3.2)];
    let mut days = vec![];
    let (mut region, mut category) = (vec![], vec![]);
    let (mut price, mut discount, mut ads, mut visits, mut units, mut sales) = (vec![], vec![], vec![], vec![], vec![], vec![]);
    for m in 0..36i64 {
        let month = m % 12;
        let season = 1.0 + 0.18 * ((month as f64 - 10.0) / 12.0 * TAU).cos() + if month == 11 { 0.25 } else { 0.0 };
        for (rn, rf) in regions {
            for (cn, base, vol) in categories {
                let p = round(base * (1.0 + 0.002 * m as f64) * (0.05 * z(r)).exp(), 2);
                let d = round((8.0 + 5.0 * z(r)).clamp(0.0, 25.0), 1);
                let a = round(900.0 * rf * (0.35 * z(r)).exp(), 0);
                let v = round(5_200.0 * rf * season * (0.08 * z(r)).exp() + 0.6 * a, 0);
                let u = round(
                    vol * rf * season * (1.0 + 0.006 * m as f64) * (260.0 + 0.05 * v + 0.11 * a + 9.0 * d) * (p / base).powf(-1.4) * (0.07 * z(r)).exp(),
                    0,
                );
                days.push(epoch_ms(2023 + m / 12, month + 1, 1));
                region.push(rn);
                category.push(cn);
                price.push(p);
                discount.push(d);
                ads.push(a);
                visits.push(v);
                units.push(u);
                sales.push(round(u * p * (1.0 - d / 100.0), 2));
            }
        }
    }
    Table::new(vec![
        date("fecha", days),
        text("region", &region),
        text("categoria", &category),
        Column::numeric("precio", price),
        Column::numeric("descuento_pct", discount),
        Column::numeric("publicidad", ads),
        Column::numeric("visitas", visits),
        Column::numeric("unidades", units),
        Column::numeric("ventas", sales),
    ])
}

fn trial(r: &mut StatRng) -> Table {
    let n = 240;
    let centres = ["Madrid", "Barcelona", "Valencia"];
    let (mut id, mut group, mut centre, mut sex) = (vec![], vec![], vec![], vec![]);
    let (mut age, mut before, mut after, mut gain, mut marker, mut response) = (vec![], vec![], vec![], vec![], vec![], vec![]);
    for i in 0..n {
        let treated = i % 2 == 1;
        let a = round((52.0 + 11.0 * z(r)).clamp(20.0, 85.0), 0);
        let b = round(148.0 + 11.0 * z(r) + 0.15 * (a - 52.0), 1);
        // The treatment has a larger effect but also a larger spread.
        let mut effect = if treated { 11.0 + 10.5 * z(r) } else { 4.0 + 4.5 * z(r) };
        if open_uniform(r) < 0.05 {
            effect += if treated { 40.0 } else { -18.0 };
        }
        let f = round(b - effect, 1);
        let m = round((1.2 + if treated { 0.45 } else { 0.0 } + 0.8 * z(r)).exp(), 3);
        let logit = -1.1 + if treated { 1.0 } else { 0.0 } + 0.09 * (b - f - 7.0) - 0.02 * (a - 52.0);
        id.push(f64::from(i + 1));
        group.push(if treated { "tratamiento" } else { "control" });
        centre.push(centres[(open_uniform(r) * 3.0) as usize % 3]);
        sex.push(if open_uniform(r) < 0.52 { "F" } else { "M" });
        age.push(a);
        before.push(b);
        after.push(if open_uniform(r) < 0.02 { f64::NAN } else { f });
        gain.push(round(b - f, 1));
        marker.push(m);
        response.push(f64::from(u8::from(open_uniform(r) < 1.0 / (1.0 + (-logit).exp()))));
    }
    Table::new(vec![
        Column::numeric("paciente", id),
        text("grupo", &group),
        text("centro", &centre),
        text("sexo", &sex),
        Column::numeric("edad", age),
        Column::numeric("presion_basal", before),
        Column::numeric("presion_final", after),
        Column::numeric("reduccion", gain),
        Column::numeric("biomarcador", marker),
        Column::numeric("respuesta", response),
    ])
}

fn demand(r: &mut StatRng) -> Table {
    let n = 1_096i64;
    let start = epoch_ms(2023, 1, 1);
    let (mut days, mut y, mut temp, mut promo, mut holiday) = (vec![], vec![], vec![], vec![], vec![]);
    let mut noise = 0.0;
    for t in 0..n {
        let tf = t as f64;
        let year = tf / 365.25 * TAU;
        // 1 January 2023 was a Sunday.
        let weekday = t % 7;
        let week = [-14.0, 6.0, 8.0, 9.0, 11.0, 4.0, -24.0][weekday as usize];
        let c = 15.0 - 9.0 * (year - 0.35).cos() + 2.2 * z(r);
        let p = f64::from(u8::from(open_uniform(r) < 0.06));
        let h = f64::from(u8::from(matches!(t % 365, 0 | 5 | 120 | 226 | 284 | 304 | 339 | 341 | 358)));
        noise = 0.45 * noise + 4.2 * z(r);
        let mut v = 210.0 + 0.045 * tf + week + 26.0 * (year - 0.6).cos() + 9.0 * (2.0 * year).sin() + 24.0 * p - 35.0 * h + noise;
        if matches!(t, 187 | 402 | 640 | 911) {
            v += 95.0;
        }
        days.push(start + t * 86_400_000);
        y.push(round(v, 1));
        temp.push(round(c, 1));
        promo.push(p);
        holiday.push(h);
    }
    Table::new(vec![
        date("fecha", days),
        Column::numeric("demanda", y),
        Column::numeric("temperatura", temp),
        Column::numeric("promocion", promo),
        Column::numeric("festivo", holiday),
    ])
}

fn project(r: &mut StatRng) -> Table {
    let n = 120i64;
    let (mut days, mut price, mut volume, mut variable, mut fixed, mut energy) = (vec![], vec![], vec![], vec![], vec![], vec![]);
    let (mut lp, mut le) = (0.0f64, 0.0f64);
    for m in 0..n {
        let common = z(r);
        lp = 0.8 * lp + 0.035 * common;
        le = 0.85 * le + 0.06 * (0.5 * common + 0.866 * z(r));
        days.push(epoch_ms(2016 + m / 12, m % 12 + 1, 1));
        let p = 118.0 * lp.exp();
        price.push(round(p, 2));
        volume.push(round((10_400.0 + 750.0 * z(r) - 38.0 * (p - 118.0)).max(4_000.0), 0));
        let e = 54.0 * le.exp();
        energy.push(round(e, 2));
        variable.push(round(41.0 + 0.42 * e + 1.8 * z(r), 2));
        fixed.push(round(212_000.0 * (0.03 * z(r)).exp(), 0));
    }
    Table::new(vec![
        date("mes", days),
        Column::numeric("precio_venta", price),
        Column::numeric("volumen", volume),
        Column::numeric("coste_energia", energy),
        Column::numeric("coste_variable_unitario", variable),
        Column::numeric("coste_fijo", fixed),
    ])
}

fn assets(r: &mut StatRng) -> Table {
    // (name, annual return, annual volatility, market beta share)
    let spec = [
        ("Renta_variable_Europa", 0.075, 0.17, 0.85),
        ("Renta_variable_EEUU", 0.095, 0.18, 0.88),
        ("Emergentes", 0.10, 0.23, 0.72),
        ("Bonos_soberanos", 0.028, 0.055, -0.25),
        ("Bonos_corporativos", 0.042, 0.075, 0.35),
        ("Oro", 0.05, 0.15, 0.05),
    ];
    let n = 1_250usize;
    let mut day = epoch_ms(2021, 1, 4);
    let mut days = Vec::with_capacity(n);
    let mut returns = vec![Vec::with_capacity(n); spec.len()];
    // Shared GARCH(1,1) variance with unit mean: 0.05 + 0.08 e^2 + 0.87 h.
    let mut h: f64 = 1.0;
    for _ in 0..n {
        days.push(day);
        day += 86_400_000;
        while matches!((day / 86_400_000 + 4).rem_euclid(7), 0 | 6) {
            day += 86_400_000;
        }
        let market = z(r);
        for ((_, mu, sigma, b), out) in spec.iter().zip(&mut returns) {
            let e = b * market + (1.0 - b * b).sqrt() * z(r);
            out.push(round(mu / 252.0 + sigma / 252f64.sqrt() * h.sqrt() * e, 6));
        }
        h = 0.05 + 0.08 * h * market * market + 0.87 * h;
    }
    let mut cols = vec![date("fecha", days)];
    cols.extend(spec.iter().zip(returns).map(|(s, v)| Column::numeric(s.0, v)));
    Table::new(cols)
}

/// Distance at which a coin stops: a 2³·3² design with an interaction between
/// the angle and the height, mild skewness and two failed throws.
fn coins(r: &mut StatRng) -> Table {
    let coins = [("2 €", 0.0), ("20 c", 0.05), ("2 c", -0.42)];
    let hands = [("derecha", 0.19), ("izquierda", -0.19)];
    let students = [("al_1", 0.0), ("al_2", 0.03)];
    let heights = ["20 cm", "brazo_H", "brazo_V"];
    // Distance in metres by angle and height.
    let base = [[1.75, 2.35, 2.6], [1.85, 3.3, 2.75]];
    let mut runs = Vec::with_capacity(72);
    for (coin, a) in coins {
        for (hand, b) in hands {
            for angle in 0..2 {
                for (student, c) in students {
                    for (h, height) in heights.into_iter().enumerate() {
                        runs.push((coin, hand, angle, student, height, base[angle][h] + a + b + c));
                    }
                }
            }
        }
    }
    shuffle(&mut runs, r);
    let y = runs
        .iter()
        .enumerate()
        .map(|(i, x)| {
            // The coin slipped in one throw and rolled away in another.
            let slip = match i {
                26 => -1.2,
                53 => 1.35,
                _ => 0.0,
            };
            // Long throws spread a little more than short ones.
            let noise = ((0.3 * z(r)).exp() - 1.0) / 0.3;
            round(x.5 + 0.2 * noise + slip, 2)
        })
        .collect();
    let column = |f: &dyn Fn(&(&'static str, &'static str, usize, &'static str, &'static str, f64)) -> &'static str| runs.iter().map(f).collect::<Vec<_>>();
    Table::new(vec![
        Column::numeric("orden", (1..=72).map(f64::from).collect()),
        text("moneda", &column(&|x| x.0)),
        text("mano", &column(&|x| x.1)),
        Column::numeric("angulo", runs.iter().map(|x| 45.0 * x.2 as f64).collect()),
        text("alumno", &column(&|x| x.3)),
        text("altura", &column(&|x| x.4)),
        Column::numeric("distancia", y),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::to_table;
    use stataxis_stats::{descriptive, means, normality};

    #[test]
    fn deterministic_and_well_formed() {
        for s in &SAMPLES {
            let a = generate(s.name, None).unwrap();
            // Every column can be found by the name it shows.
            assert!(a.get_column_names().iter().all(|c| stataxis_core::i18n::local(c) == c.as_str()), "{}", s.name);
            assert!(a.equals_missing(&generate(s.name, None).unwrap()), "{}", s.name);
            assert!(!a.equals_missing(&generate(s.name, Some(1)).unwrap()), "{}", s.name);
            assert!(a.height() >= 20);
        }
        assert!(generate("otro", None).is_err());
    }

    #[test]
    fn trial_violates_assumptions_on_purpose() {
        let t = to_table(&generate("ensayo_clinico_ab", None).unwrap(), &[]).unwrap();
        let g = t.grouped("reduccion", "grupo").unwrap();
        assert!(means::levene(&g, true).unwrap().1 < 0.05);
        assert!(normality::shapiro_wilk(&g[1].1).unwrap().p_value < 0.01);
        assert!(means::t_test(&g[0].1, &g[1].1, true, 0.05).unwrap().p_value < 0.001);
    }

    #[test]
    fn portfolio_moments_are_plausible() {
        let t = to_table(&generate("activos_cartera", None).unwrap(), &[]).unwrap();
        let sd = |n| descriptive::std_dev(t.numeric(n).unwrap()) * 252f64.sqrt();
        assert!((0.12..0.26).contains(&sd("Renta_variable_EEUU")));
        assert!(sd("Bonos_soberanos") < 0.08);
        // Weekends are skipped.
        let ColumnData::Datetime(d) = &t.columns[0].data else { panic!() };
        assert!(d.iter().flatten().all(|ms| !matches!((ms / 86_400_000 + 4).rem_euclid(7), 0 | 6)));
    }
}
