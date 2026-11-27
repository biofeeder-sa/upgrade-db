mod db;

use std::{process, env};
use http_req::request;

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
    let modules: Vec<&str> = modules_name.split(',').collect();
    let mut failed: Vec<String> = Vec::new();
    // Por cada base encontrada se procesa el upgrade / test
    // Un fallo en una base no debe detener el recorrido de las demas
    for db_name in databases {
        let mut conn = match db::connect(&credentials, &db_name) {
            Ok(conn) => conn,
            Err(r) => {
                println!("ERROR en la base {}, no se pudo conectar. {}", db_name, pg_msg(&r));
                failed.push(db_name);
                continue;
            }
        };
        if testing{
            let mut ok = true;

            // La peticion hace que Odoo cargue el registro de la base, que es
            // lo que ejecuta la actualizacion de los modulos marcados
            let url = format!("https://{}.api.aquasonic.io/web/login", db_name);
            let mut writer = Vec::new();
            match request::get(url, &mut writer) {
                Ok(response) => {
                    let status = response.status_code();
                    if !(status.is_success() || status.is_redirect()) {
                        println!("ERROR en la base {}, Odoo respondio HTTP {}", db_name, status);
                        ok = false;
                    }
                }
                Err(r) => {
                    println!("ERROR en la base {}, fallo la peticion HTTP. {}", db_name, r);
                    ok = false;
                }
            }

            // Si quedan modulos pendientes la actualizacion no termino
            match conn.query(PENDING_QUERY, &[]) {
                Ok(rows) => {
                    if !rows.is_empty() {
                        let pending: Vec<String> = rows
                            .iter()
                            .map(|row| format!("{} ({})", row.get::<_, String>(0), row.get::<_, String>(1)))
                            .collect();
                        println!("ERROR en la base {}, modulos pendientes: {}", db_name, pending.join(", "));
                        ok = false;
                    }
                }
                Err(r) => {
                    println!("ERROR en la base {}, no se pudo consultar el estado de los modulos. {}", db_name, pg_msg(&r));
                    ok = false;
                }
            }

            let query = format!("SELECT {} FROM {} limit 1", field, table);
            if let Err(r) = conn.query(&query, &[]) {
                println!("ERROR en la base {}, no existe la columna. {}", db_name, pg_msg(&r));
                ok = false;
            }

            if ok {
                println!("{} OK", db_name);
            } else {
                failed.push(db_name);
            }
        }else{
            let mut result = conn.query(UPGRADE_QUERY, &[&modules]);
            if let Err(r) = &result {
                println!("Error al escribir la base {}", pg_msg(r));
                println!("Reintentando....");
                result = conn.query(UPGRADE_QUERY, &[&modules]);
            }
            match result{
                Ok(rows) => {
                    let marked: Vec<String> = rows.iter().map(|row| row.get(0)).collect();
                    for module_name in &modules {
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
                }
                Err(r) => {
                    println!("ERROR en la base {}. {}", db_name, pg_msg(&r));
                    failed.push(db_name);
                }
            };
        }
    }
    if !failed.is_empty() {
        println!("Bases con errores ({}): {}", failed.len(), failed.join(", "));
    }
}
