mod db;

use std::{process, env, thread};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use http_req::request;

/// Maximo de bases que se verifican a la vez en modo test
const MAX_TEST_THREADS: usize = 4;

/// Marca para actualizar los modulos indicados y, como hace el boton
/// "Actualizar" de Odoo, todos los modulos instalados que dependen de ellos
/// (directa o indirectamente). Solo toca modulos en estado 'installed'.
/// Devuelve el nombre de cada modulo marcado.
const UPGRADE_QUERY: &str = "\
    WITH RECURSIVE to_mark AS ( \
        SELECT id, name FROM ir_module_module \
        WHERE name = ANY($1) AND state = 'installed' \
      UNION \
        SELECT m.id, m.name FROM ir_module_module m \
        JOIN ir_module_module_dependency d ON d.module_id = m.id \
        JOIN to_mark t ON d.name = t.name \
        WHERE m.state = 'installed' \
    ) \
    UPDATE ir_module_module SET state = 'to upgrade' \
    WHERE id IN (SELECT id FROM to_mark) \
    RETURNING name";

/// Modulos cuya actualizacion / instalacion / desinstalacion no ha terminado
const PENDING_QUERY: &str = "\
    SELECT name, state FROM ir_module_module \
    WHERE state IN ('to upgrade', 'to install', 'to remove') \
    ORDER BY name";

/// Mensaje legible de un error de Postgres (su Display solo dice "db error")
fn pg_msg(error: &postgres::Error) -> String {
    match error.as_db_error() {
        Some(db_error) => db_error.message().to_string(),
        None => error.to_string(),
    }
}

/// Verifica una base: hace la peticion HTTP que dispara la actualizacion en
/// Odoo, comprueba que no queden modulos pendientes y que exista la columna.
/// Devuelve si la base esta bien y las lineas a mostrar.
fn test_database(credentials: &db::Credentials, db_name: &str, field: &str, table: &str) -> (bool, Vec<String>) {
    let mut lines = Vec::new();
    let mut conn = match db::connect(credentials, db_name) {
        Ok(conn) => conn,
        Err(r) => {
            lines.push(format!("ERROR en la base {}, no se pudo conectar. {}", db_name, pg_msg(&r)));
            return (false, lines);
        }
    };

    // La peticion hace que Odoo cargue el registro de la base, que es
    // lo que ejecuta la actualizacion de los modulos marcados
    let url = format!("https://{}.api.aquasonic.io/web/login", db_name);
    let mut writer = Vec::new();
    match request::get(url, &mut writer) {
        Ok(response) => {
            let status = response.status_code();
            if !(status.is_success() || status.is_redirect()) {
                lines.push(format!("ERROR en la base {}, Odoo respondio HTTP {}", db_name, status));
            }
        }
        Err(r) => lines.push(format!("ERROR en la base {}, fallo la peticion HTTP. {}", db_name, r)),
    }

    // Si quedan modulos pendientes la actualizacion no termino
    match conn.query(PENDING_QUERY, &[]) {
        Ok(rows) => {
            if !rows.is_empty() {
                let pending: Vec<String> = rows
                    .iter()
                    .map(|row| format!("{} ({})", row.get::<_, String>(0), row.get::<_, String>(1)))
                    .collect();
                lines.push(format!("ERROR en la base {}, modulos pendientes: {}", db_name, pending.join(", ")));
            }
        }
        Err(r) => lines.push(format!("ERROR en la base {}, no se pudo consultar el estado de los modulos. {}", db_name, pg_msg(&r))),
    }

    let query = format!("SELECT {} FROM {} limit 1", field, table);
    if let Err(r) = conn.query(&query, &[]) {
        lines.push(format!("ERROR en la base {}, no existe la columna. {}", db_name, pg_msg(&r)));
    }

    // Cada linea agregada hasta aqui es un error
    let ok = lines.is_empty();
    if ok {
        lines.push(format!("{} OK", db_name));
    }
    (ok, lines)
}

/// Marca los modulos (y sus dependientes) para actualizar en una base.
/// Devuelve false si no se pudo escribir en la base.
fn upgrade_database(credentials: &db::Credentials, db_name: &str, modules: &[&str]) -> bool {
    let mut conn = match db::connect(credentials, db_name) {
        Ok(conn) => conn,
        Err(r) => {
            println!("ERROR en la base {}, no se pudo conectar. {}", db_name, pg_msg(&r));
            return false;
        }
    };
    let mut result = conn.query(UPGRADE_QUERY, &[&modules]);
    if let Err(r) = &result {
        println!("Error al escribir la base {}", pg_msg(r));
        println!("Reintentando....");
        result = conn.query(UPGRADE_QUERY, &[&modules]);
    }
    match result{
        Ok(rows) => {
            let marked: Vec<String> = rows.iter().map(|row| row.get(0)).collect();
            for module_name in modules {
                if marked.iter().any(|m| m == module_name) {
                    println!("Ok base {} module: {}", db_name, module_name);
                } else {
                    // El modulo no existe o no esta instalado en esta base
                    println!("OMITIDO base {} module: {} (no esta instalado o no existe)", db_name, module_name);
                }
            }
            let dependents: Vec<&str> = marked
                .iter()
                .map(|m| m.as_str())
                .filter(|m| !modules.contains(m))
                .collect();
            if !dependents.is_empty() {
                println!("Ok base {} dependientes: {}", db_name, dependents.join(", "));
            }
            true
        }
        Err(r) => {
            println!("ERROR en la base {}. {}", db_name, pg_msg(&r));
            false
        }
    }
}

fn main() {

    // Consultamos Postgres para obtener las bases de los clientes
    // (excluye templates y la base propia del sistema)
    let mut args = env::args();
    let mut testing: bool = false;
    let _ = args.next().unwrap();
    let modules_name = args.next().unwrap();
    let mut field: String = String::new();
    let mut table: String = String::new();
    if modules_name == "test".to_string(){
        field = args.next().unwrap();
        table = args.next().unwrap();
        testing = true;
    }
    // Las credenciales se leen una sola vez para todas las bases
    let credentials = db::load_credentials();
    let databases = db::list_databases(&credentials);
    if databases.is_empty() {
        println!("No se encontraron bases de datos");
        process::exit(1);
    }
    // Un fallo en una base no debe detener el recorrido de las demas
    let mut failed: Vec<String> = Vec::new();
    if testing {
        // Cada peticion puede disparar una actualizacion completa en Odoo,
        // por eso se verifican varias bases a la vez, con un tope de hilos
        let next = AtomicUsize::new(0);
        let failed_shared = Mutex::new(Vec::new());
        let workers = MAX_TEST_THREADS.min(databases.len());
        thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| loop {
                    // Cada hilo toma la siguiente base sin procesar
                    let db_name = match databases.get(next.fetch_add(1, Ordering::Relaxed)) {
                        Some(db_name) => db_name,
                        None => break,
                    };
                    let (ok, lines) = test_database(&credentials, db_name, &field, &table);
                    // Un solo println por base para no mezclar la salida de los hilos
                    println!("{}", lines.join("\n"));
                    if !ok {
                        failed_shared.lock().unwrap().push(db_name.clone());
                    }
                });
            }
        });
        failed = failed_shared.into_inner().unwrap();
        failed.sort();
    } else {
        let modules: Vec<&str> = modules_name.split(',').collect();
        for db_name in databases {
            if !upgrade_database(&credentials, &db_name, &modules) {
                failed.push(db_name);
            }
        }
    }
    if !failed.is_empty() {
        println!("Bases con errores ({}): {}", failed.len(), failed.join(", "));
    }
}
