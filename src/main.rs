mod db;

use std::{process, env};
use std::fmt::format;
use configparser::ini::Ini;
use http_req::request;

fn main() {

    // Leemos el archivo db.ini para obtener la base de los clientes
    let mut config = Ini::new();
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
    let lector = config.load("db-upgrades.ini").unwrap_or_else(|err| {
        println!("Error al leer el archivo {}", err);
        process::exit(1);
    });
    let mut writer = Vec::new();
    if let Some(dbs) = lector.get("databases") {
        if let Some(filenames) = dbs.get("filenames").unwrap() {
            for file_name in filenames.split(',') {
                let lector_db = config.load(file_name).unwrap();
                if let Some(databases) = lector_db.get("database") {
                    if let Some(databases_name) = databases.get("db_names").unwrap() {
                        // Por cada base encontrado en el archivo se crea un cliente mqtt
                        for db_name in databases_name.split(',') {
                            let pool = db::connect(db_name).unwrap();
                            let mut conn = pool.get().unwrap();
                            if testing{
                                let url = format!("http://{}.apibiomatic.io/web/login", db_name);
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
                }
            }
        }
    }
}
