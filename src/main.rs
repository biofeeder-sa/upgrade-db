mod db;

use std::{process, env, thread};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use http_req::request;

/// Maximo de bases que se procesan a la vez en los modos test y check
const MAX_PARALLEL: usize = 4;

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

/// Usuario conectado, si puede marcar modulos y cuantos modulos estan pendientes
const CHECK_QUERY: &str = "\
    SELECT current_user::text, \
           has_table_privilege('ir_module_module', 'UPDATE'), \
           (SELECT count(*) FROM ir_module_module \
            WHERE state IN ('to upgrade', 'to install', 'to remove'))";

/// Mensaje legible de un error de Postgres (su Display solo dice "db error")
fn pg_msg(error: &postgres::Error) -> String {
    match error.as_db_error() {
        Some(db_error) => db_error.message().to_string(),
        None => error.to_string(),
    }
}

/// Hace un GET a la pagina de login de Odoo de la base indicada.
/// Odoo carga el registro de la base al atender la peticion, que es lo que
/// ejecuta la actualizacion de los modulos marcados.
fn login_get(db_name: &str) -> Result<(), String> {
    let url = format!("https://{}.api.aquasonic.io/web/login", db_name);
    let mut writer = Vec::new();
    match request::get(url, &mut writer) {
        Ok(response) => {
            let status = response.status_code();
            if status.is_success() || status.is_redirect() {
                Ok(())
            } else {
                Err(format!("Odoo respondio HTTP {}", status))
            }
        }
        Err(r) => Err(format!("fallo la peticion HTTP. {}", r)),
    }
}

/// Comprobacion de solo lectura: verifica que se puede conectar a la base,
/// con que usuario, que ese usuario podria marcar modulos y que Odoo responde.
/// No escribe nada. Si la base tiene modulos pendientes no hace el GET, porque
/// esa peticion dispararia la actualizacion.
fn check_database(credentials: &db::Credentials, db_name: &str) -> (bool, Vec<String>) {
    let mut conn = match db::connect(credentials, db_name) {
        Ok(conn) => conn,
        Err(r) => return (false, vec![format!("ERROR en la base {}, no se pudo conectar. {}", db_name, pg_msg(&r))]),
    };

    let row = match conn.query_one(CHECK_QUERY, &[]) {
        Ok(row) => row,
        Err(r) => return (false, vec![format!("ERROR en la base {}, no se pudo leer ir_module_module. {}", db_name, pg_msg(&r))]),
    };
    let user: String = row.get(0);
    let can_update: bool = row.get(1);
    let pending: i64 = row.get(2);

    let mut lines = Vec::new();
    let mut ok = true;
    if !can_update {
        lines.push(format!("ERROR en la base {}, el usuario {} no tiene permiso de UPDATE sobre ir_module_module", db_name, user));
        ok = false;
    }

    let http = if pending > 0 {
        lines.push(format!("AVISO base {}: {} modulos pendientes, se omite el GET para no disparar la actualizacion", db_name, pending));
        "GET omitido"
    } else if let Err(message) = login_get(db_name) {
        lines.push(format!("ERROR en la base {}, {}", db_name, message));
        ok = false;
        "GET fallido"
    } else {
        "GET correcto"
    };

    if ok {
        lines.push(format!("{} OK (usuario {}, permiso de escritura, {})", db_name, user, http));
    }
    (ok, lines)
}

/// Procesa las bases en paralelo, con un maximo de MAX_PARALLEL hilos.
/// Devuelve, ordenadas, las bases en las que `process` indico un fallo.
fn run_parallel<F>(databases: &[String], process: F) -> Vec<String>
where
    F: Fn(&str) -> (bool, Vec<String>) + Sync,
{
    let next = AtomicUsize::new(0);
    let failed = Mutex::new(Vec::new());
    let workers = MAX_PARALLEL.min(databases.len());
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                // Cada hilo toma la siguiente base sin procesar
                let db_name = match databases.get(next.fetch_add(1, Ordering::Relaxed)) {
                    Some(db_name) => db_name,
                    None => break,
                };
                let (ok, lines) = process(db_name);
                // Un solo println por base para no mezclar la salida de los hilos
                println!("{}", lines.join("\n"));
                if !ok {
                    failed.lock().unwrap().push(db_name.clone());
                }
            });
        }
    });
    let mut failed = failed.into_inner().unwrap();
    failed.sort();
    failed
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

    if let Err(message) = login_get(db_name) {
        lines.push(format!("ERROR en la base {}, {}", db_name, message));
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
    // "check" solo comprueba conexion, usuario y respuesta de Odoo; no escribe
    let checking = modules_name == "check";
    // Las credenciales se leen una sola vez para todas las bases
    let credentials = db::load_credentials();
    let databases = db::list_databases(&credentials);
    if databases.is_empty() {
        println!("No se encontraron bases de datos");
        process::exit(1);
    }
    // Un fallo en una base no debe detener el recorrido de las demas
    let mut failed: Vec<String> = Vec::new();
    if checking {
        failed = run_parallel(&databases, |db_name| check_database(&credentials, db_name));
    } else if testing {
        // Cada peticion puede disparar una actualizacion completa en Odoo,
        // por eso se verifican varias bases a la vez, con un tope de hilos
        failed = run_parallel(&databases, |db_name| test_database(&credentials, db_name, &field, &table));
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
