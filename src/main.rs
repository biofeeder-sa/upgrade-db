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
    let mut writer = Vec::new();
    // Por cada base encontrada se procesa el upgrade / test
    for db_name in databases {
        let pool = db::connect(&db_name).unwrap();
        let mut conn = pool.get().unwrap();
        if testing{
            let url = format!("https://{}.api.aquasonic.io/web/login", db_name);
            let _ = request::get(url, &mut writer).unwrap();
            let query = format!("SELECT {} FROM {} limit 1", field, table);
            let result = conn.query(&query, &[]);
            match result{
                Ok(_) => println!("{} OK", db_name),
                Err(r) => {
                    println!("ERROR en la base {}, no existe la columna. {}", db_name, r);
                }
            };
        }else{
            for module_name in modules_name.split(',') {
                let result = conn.execute("UPDATE ir_module_module set state='to upgrade' where name=$1", &[&module_name]);
                match result{
                    Ok(_) => println!("Ok base {} module: {}", db_name, module_name),
                    Err(r) => {
                        println!("Error al escribir la base {}", r);
                        println!("Reintentando....");
                        let r = conn.execute("UPDATE ir_module_module set state='to upgrade' where name=$1", &[&module_name]);
                        println!("Fue exitoso? {:?}", r);
                    }
                };
            }
        }
    }
}
