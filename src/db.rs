use std::process;
use configparser::ini::Ini;
use r2d2_postgres::PostgresConnectionManager;
use r2d2::Pool;
use postgres::NoTls;

/// Connect to database an return an optional connection
/// If errors occurs exit program
fn get_conn(dbname: &str, host: &str, db_user: &str, password: &str, db_port: &str) -> Option<Pool<PostgresConnectionManager<NoTls>>>{

    // Tenemos los parametros para conexion a la base de datos
    let params =format!("host={} user={} dbname={} password={} port={}", host, db_user, dbname, password, db_port);
    let manager = PostgresConnectionManager::new(
        params.as_str().parse().unwrap(),
        NoTls,
    );

    let pool = Pool::new(manager);

    // Conectamos a la base de datos
    match pool{
        Ok(connection) => Some(connection),
        Err(error) => {
            print!("Ocurrio un error al crear conexion {}", error);
            None
        }
    }
}

/// Lee las credenciales de conexion desde db.ini
fn load_credentials() -> Option<(String, String, String, String)> {
    let mut config = Ini::new();
    let parser = config.load("/var/local/communication/db.ini").unwrap_or_else(|err|{
        println!("No se pudo leer el archivo {}", err);
        process::exit(1);
    });

    let section = parser.get("database").unwrap();

    let host = section.get("host").unwrap().as_ref()?.clone();
    let db_user = section.get("db_user").unwrap().as_ref()?.clone();
    let db_password = section.get("db_password").unwrap().as_ref()?.clone();
    let db_port = section
        .get("db_port")
        .and_then(|v| v.clone())
        .unwrap_or_else(|| String::from("5432"));

    Some((host, db_user, db_password, db_port))
}

/// Lista las bases de datos del servidor Postgres, excluyendo las del sistema
pub fn list_databases() -> Vec<String> {
    let (host, db_user, db_password, db_port) = match load_credentials() {
        Some(creds) => creds,
        None => {
            println!("No se pudieron obtener las credenciales de la base de datos");
            process::exit(1);
        }
    };

    // Conectamos a la base del sistema para consultar el catalogo
    let pool = match get_conn("postgres", &host, &db_user, &db_password, &db_port) {
        Some(pool) => pool,
        None => {
            println!("No se pudo conectar a la base postgres para listar bases");
            process::exit(1);
        }
    };

    let mut conn = pool.get().unwrap_or_else(|err| {
        println!("Error al obtener conexion del pool: {}", err);
        process::exit(1);
    });

    // Excluimos templates y la base propia de postgres
    let rows = conn
        .query(
            "SELECT datname FROM pg_database \
             WHERE datistemplate = false AND datname <> 'postgres' \
             ORDER BY datname",
            &[],
        )
        .unwrap_or_else(|err| {
            println!("Error al consultar las bases de datos: {}", err);
            process::exit(1);
        });

    rows.iter().map(|row| row.get::<_, String>(0)).collect()
}

/// Connect to database
pub fn connect(dbname: &str) -> Option<Pool<PostgresConnectionManager<NoTls>>>{
    let (host, db_user, db_password, db_port) = load_credentials()?;

    // Conectamos a la base de datos
    get_conn(dbname, host.as_str(), db_user.as_str(), db_password.as_str(), db_port.as_str())
}
