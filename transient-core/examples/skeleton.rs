//! Esqueleto de dos nodos que se comunican (comunicaciones no realtime).
//!
//! Terminal 1:
//! ```text
//! cargo run --offline -p transient-core --example skeleton -- --start localhost:9000
//! ```
//! Terminal 2:
//! ```text
//! cargo run --offline -p transient-core --example skeleton -- --start localhost:9001 --add localhost:9000 n
//! ```
//! En la consola de cualquier nodo:
//!   `ping`    -> ejecuta en el par una computación y trae el resultado aquí
//!   `status`  -> pide un texto y lo manda al par (entrega exactly-once)
//!   `durable` -> tarea con checkpoint; sobrevive a kill -9 y se reanuda con `jobs exec`
//! Cada comando es una `option()` con su propia clave: los comandos no interfieren
//! entre sí ni con el flujo `add` de la consola.

use std::time::Duration;
use transient_core::*;

/// El primer nodo conocido además de este: el par.
fn peer(nodes: &[Node]) -> Node {
    nodes[1].clone()
}

/// Comando `ping`: pide al par su número de serie. run_at ejecuta la computación en el
/// otro nodo y devuelve el resultado aquí, sin protocolo manual.
fn ping_cmd() -> Cloud<()> {
    cdo! {
        local(option("ping", "llamar al par y pedir su número de serie"));
        let nodes = local(get_nodes());
        let serial = run_at(peer(&nodes), local(lift(|| {
            println!("[peer] respondiendo número de serie");
            42i64
        })));
        local(lift(move || println!("[self] el par respondió: {serial}")))
    }
}

/// Comando `status`: pide un texto y lo manda al par, que lo registra.
fn status_cmd() -> Cloud<()> {
    cdo! {
        local(option("status", "mandar un mensaje al par"));
        // el input se registra solo mientras este comando está activo (ident único "input")
        let msg = local(input::<String>("mensaje para el par: "));
        let nodes = local(get_nodes());
        run_at(peer(&nodes), local(lift({ let m = msg.clone(); move || {
            println!("[peer] recibió del par: {}", m.as_str());
            m.clone()
        } }))); 
        local(lift(|| println!("[self] mensaje entregado (exactly-once entre nodos del clúster)")))
    }
}

/// Comando `durable`: tarea con checkpoint. Si el proceso muere, `jobs exec` reanuda.
fn durable_cmd() -> Cloud<()> {
    cdo! {
        local(option("durable", "tarea durable con checkpoint (sobrevive a kill -9)"));
        let a = local(lift(|| { println!("[durable] paso 1"); 1i64 }));
        job(); // checkpoint: lo anterior no se repite tras reiniciar
        let b = local(lift(move || {
            println!("[durable] paso 2 (mate el proceso aquí y pruebe jobs exec)");
            std::thread::sleep(Duration::from_secs(3));
            a + 1
        }));
        local(lift(move || println!("[durable] hecho: {b}")))
    }
}

/// El programa del nodo: cada comando es una opción con su propia clave (no colisionan
/// entre sí ni con los inputs del flujo `add`). Se componen con `|`: cuando una se
/// dispara, las demás siguen esperando su palabra.
fn program() -> Cloud<()> {
    ping_cmd() | status_cmd() | durable_cmd()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let rest = &args[..];
    // El programa vive en TODOS los nodos del clúster; solo cambia el arranque.
    let _: Result<(), String> = keep_args(rest, init_node(input_nodes() | program()));
}
