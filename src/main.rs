mod db;

use std::{process, env};
use http_req::request;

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
    let databases = db::list_databases();
    if databases.is_empty() {
        println!("No se encontraron bases de datos");
        process::exit(1);
    }
    // Solo se marcan los modulos que ya estan instalados en la base
    let upgrade_query = "UPDATE ir_module_module set state='to upgrade' where name=$1 and state='installed'";
    let mut failed: Vec<String> = Vec::new();
    // Por cada base encontrada se procesa el upgrade / test
    // Un fallo en una base no debe detener el recorrido de las demas
    for db_name in databases {
        let pool = match db::connect(&db_name) {
            Some(pool) => pool,
            None => {
                println!("ERROR en la base {}, no se pudo crear la conexion", db_name);
                failed.push(db_name);
                continue;
            }
        };
        let mut conn = match pool.get() {
            Ok(conn) => conn,
            Err(r) => {
                println!("ERROR en la base {}, no se pudo conectar. {}", db_name, r);
                failed.push(db_name);
                continue;
            }
        };
        if testing{
            let url = format!("https://{}.api.aquasonic.io/web/login", db_name);
            let mut writer = Vec::new();
            if let Err(r) = request::get(url, &mut writer) {
                println!("ERROR en la base {}, fallo la peticion HTTP. {}", db_name, r);
                failed.push(db_name.clone());
            }
            let query = format!("SELECT {} FROM {} limit 1", field, table);
            let result = conn.query(&query, &[]);
            match result{
                Ok(_) => println!("{} OK", db_name),
                Err(r) => {
                    println!("ERROR en la base {}, no existe la columna. {}", db_name, r);
                    failed.push(db_name.clone());
                }
            };
        }else{
            for module_name in modules_name.split(',') {
                let mut result = conn.execute(upgrade_query, &[&module_name]);
                if let Err(r) = &result {
                    println!("Error al escribir la base {}", r);
                    println!("Reintentando....");
                    result = conn.execute(upgrade_query, &[&module_name]);
                }
                match result{
                    // 0 filas: el modulo no existe o no esta instalado en esta base
                    Ok(0) => println!("OMITIDO base {} module: {} (no esta instalado o no existe)", db_name, module_name),
                    Ok(_) => println!("Ok base {} module: {}", db_name, module_name),
                    Err(r) => {
                        println!("ERROR en la base {} module: {}. {}", db_name, module_name, r);
                        failed.push(db_name.clone());
                    }
                };
            }
        }
    }
    if !failed.is_empty() {
        failed.dedup();
        println!("Bases con errores ({}): {}", failed.len(), failed.join(", "));
    }
}
