use std::process;
use configparser::ini::Ini;
use postgres::{Client, Config, NoTls};

const CREDENTIALS_FILE: &str = "/var/local/communication/db.ini";

/// Credenciales de conexion al servidor Postgres
pub struct Credentials {
    host: String,
    user: String,
    password: String,
    port: u16,
}

/// Lee las credenciales de conexion desde db.ini
/// Si no se pueden obtener termina el programa
pub fn load_credentials() -> Credentials {
    let mut config = Ini::new();
    if let Err(err) = config.load(CREDENTIALS_FILE) {
        println!("No se pudo leer el archivo {}", err);
        process::exit(1);
    }

    let required = |key: &str| {
        config.get("database", key).unwrap_or_else(|| {
            println!("Falta la clave {} en la seccion [database] de {}", key, CREDENTIALS_FILE);
            process::exit(1);
        })
    };

    let port = match config.get("database", "db_port") {
        Some(value) => value.parse().unwrap_or_else(|_| {
            println!("El valor de db_port no es un puerto valido: {}", value);
            process::exit(1);
        }),
        None => 5432,
    };

    Credentials {
        host: required("host"),
        user: required("db_user"),
        password: required("db_password"),
        port,
    }
}

/// Abre una conexion directa a la base indicada
pub fn connect(credentials: &Credentials, dbname: &str) -> Result<Client, postgres::Error> {
    Config::new()
        .host(&credentials.host)
        .port(credentials.port)
        .user(&credentials.user)
        .password(&credentials.password)
        .dbname(dbname)
        .connect(NoTls)
}

/// Lista las bases de datos del servidor Postgres, excluyendo las del sistema
pub fn list_databases(credentials: &Credentials) -> Vec<String> {
    // Conectamos a la base del sistema para consultar el catalogo
    let mut conn = connect(credentials, "postgres").unwrap_or_else(|err| {
        println!("No se pudo conectar a la base postgres para listar bases: {}", err);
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
