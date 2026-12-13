//! The prompt library and the quick-ask window settings.
//!
//! A prompt is a reusable piece of text that [`Action::InsertPrompt`] pastes
//! into the focused application, usually an AI chat input. Bindings name a
//! prompt by its `id`, so editing the text in one place updates every Actions
//! Ring slot or button that inserts it.
//!
//! [`Action::InsertPrompt`]: crate::binding::Action::InsertPrompt

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Placeholder a prompt's text may contain; the selected text replaces it.
pub const SELECTION_PLACEHOLDER: &str = "{selection}";

/// Placeholder a prompt's text may contain; the clipboard text replaces it.
pub const CLIPBOARD_PLACEHOLDER: &str = "{clipboard}";

/// One reusable prompt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prompt {
    /// Stable identifier bindings use to name this prompt.
    pub id: String,
    /// Short name shown in pickers and on Actions Ring slots.
    pub title: String,
    /// The text inserted. May contain [`SELECTION_PLACEHOLDER`] and
    /// [`CLIPBOARD_PLACEHOLDER`].
    pub text: String,
    /// Free-form group the library is organised by, such as "Code".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub context: String,
    /// Starred prompts are listed first.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub favorite: bool,
    /// Press Enter after inserting, to send the prompt at once.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub submit: bool,
}

impl Prompt {
    /// Whether inserting this prompt first needs the current selection.
    #[must_use]
    pub fn uses_selection(&self) -> bool {
        self.text.contains(SELECTION_PLACEHOLDER)
    }

    /// Whether inserting this prompt reads the clipboard.
    #[must_use]
    pub fn uses_clipboard(&self) -> bool {
        self.text.contains(CLIPBOARD_PLACEHOLDER)
    }

    /// The text to insert, with the placeholders replaced.
    #[must_use]
    pub fn render(&self, selection: &str, clipboard: &str) -> String {
        self.text
            .replace(SELECTION_PLACEHOLDER, selection)
            .replace(CLIPBOARD_PLACEHOLDER, clipboard)
    }
}

/// Why a prompt library cannot load.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum PromptLibraryError {
    /// A prompt has an empty or padded id.
    #[error("prompt id {0:?} must be non-empty and have no surrounding whitespace")]
    InvalidId(String),
    /// Two prompts share an id.
    #[error("prompt id {0:?} is used twice")]
    DuplicateId(String),
    /// A prompt has no text to insert.
    #[error("prompt {0:?} has no text")]
    EmptyText(String),
}

/// Every configured prompt, in the user's order, with unique ids.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<Prompt>", into = "Vec<Prompt>")]
pub struct PromptLibrary(Vec<Prompt>);

impl PromptLibrary {
    /// Validate and wrap `prompts`.
    ///
    /// # Errors
    ///
    /// Returns the first invalid id, duplicate id, or empty text found.
    pub fn new(prompts: Vec<Prompt>) -> Result<Self, PromptLibraryError> {
        let mut seen = BTreeSet::new();
        for prompt in &prompts {
            if prompt.id.is_empty() || prompt.id.trim() != prompt.id {
                return Err(PromptLibraryError::InvalidId(prompt.id.clone()));
            }
            if !seen.insert(prompt.id.as_str()) {
                return Err(PromptLibraryError::DuplicateId(prompt.id.clone()));
            }
            if prompt.text.trim().is_empty() {
                return Err(PromptLibraryError::EmptyText(prompt.id.clone()));
            }
        }
        Ok(Self(prompts))
    }

    /// The prompt `id` names.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Prompt> {
        self.0.iter().find(|prompt| prompt.id == id)
    }

    /// Every prompt, in the user's order.
    #[must_use]
    pub fn prompts(&self) -> &[Prompt] {
        &self.0
    }

    /// Whether no prompt is configured.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The prompts shipped with the app, offered when the library is empty
    /// and restored on request.
    #[must_use]
    pub fn starter() -> Self {
        Self(starter_prompts())
    }
}

impl TryFrom<Vec<Prompt>> for PromptLibrary {
    type Error = PromptLibraryError;

    fn try_from(prompts: Vec<Prompt>) -> Result<Self, Self::Error> {
        Self::new(prompts)
    }
}

impl From<PromptLibrary> for Vec<Prompt> {
    fn from(library: PromptLibrary) -> Self {
        library.0
    }
}

/// The starter library as `(id, context, title, text)` rows: short prompts
/// that help across projects.
const STARTER: &[(&str, &str, &str, &str)] = &[
    (
        "explicar-erro",
        "Código",
        "Explicar erro",
        "Explique a causa deste erro e proponha a correção mínima, apontando o arquivo e a linha:\n\n{selection}",
    ),
    (
        "refatorar",
        "Código",
        "Refatorar",
        "Refatore o código selecionado para ficar mais simples e legível, sem mudar o comportamento. Mostre o diff e explique cada mudança em uma linha.\n\n{selection}",
    ),
    (
        "achar-bugs",
        "Código",
        "Achar bugs",
        "Procure bugs, casos de borda e condições de corrida neste código. Liste cada problema com o motivo e a correção sugerida, do mais grave ao menos grave.\n\n{selection}",
    ),
    (
        "planejar",
        "Planejamento",
        "Planejar antes",
        "Antes de escrever código, leia os arquivos relevantes e proponha um plano em passos curtos, com os arquivos que vai mudar e os riscos. Espere minha aprovação antes de implementar.",
    ),
    (
        "revisar-diff",
        "Revisão",
        "Revisar diff",
        "Revise as mudanças ainda não commitadas (git diff). Aponte problemas de correção, segurança, performance e legibilidade, do mais grave ao menos grave, e diga o que falta testar.",
    ),
    (
        "checar-pedido",
        "Revisão",
        "Cobre o pedido?",
        "Compare as mudanças atuais com o pedido original. Diga o que foi atendido, o que faltou e o que foi feito a mais sem ter sido pedido.",
    ),
    (
        "escrever-testes",
        "Testes",
        "Escrever testes",
        "Escreva testes para o código selecionado cobrindo o caminho feliz, casos de borda e erros, seguindo o padrão de testes que o projeto já usa.\n\n{selection}",
    ),
    (
        "corrigir-testes",
        "Testes",
        "Rodar e corrigir testes",
        "Rode a suíte de testes. Para cada falha, encontre a causa raiz e corrija o código (não o teste, a menos que o teste esteja errado). Repita até passar e resuma o que mudou.",
    ),
    (
        "mensagem-commit",
        "Git",
        "Mensagem de commit",
        "Escreva uma mensagem de commit no padrão Conventional Commits para as mudanças staged: título no imperativo com até 72 caracteres e um corpo curto explicando o porquê.",
    ),
    (
        "descricao-pr",
        "Git",
        "Descrição de PR",
        "Escreva a descrição de um pull request para esta branch com três seções: o que muda, por que muda e como testar.",
    ),
    (
        "documentar",
        "Docs",
        "Documentar",
        "Documente o código selecionado: o que faz, parâmetros, retorno, erros possíveis e um exemplo de uso, no estilo de documentação que o projeto já usa.\n\n{selection}",
    ),
    (
        "atualizar-readme",
        "Docs",
        "Atualizar README",
        "Atualize o README com o que mudou neste trabalho: instalação, configuração e uso. Mantenha o tom e a estrutura atuais.",
    ),
    (
        "revisar-sql",
        "Dados",
        "Revisar SQL",
        "Revise esta query: correção dos joins e filtros, duplicação de linhas, tratamento de nulos e performance (índices, filtros cedo). Proponha a versão corrigida.\n\n{selection}",
    ),
    (
        "explicar-pandas",
        "Dados",
        "Explicar transformação",
        "Explique passo a passo o que esta transformação de dados faz, qual é o formato de entrada e de saída, e onde ela pode perder ou duplicar linhas.\n\n{selection}",
    ),
    (
        "qualidade-dados",
        "Dados",
        "Validar dados",
        "Sugira validações de qualidade para este conjunto de dados: tipos, nulos, faixas válidas, unicidade de chaves e consistência entre colunas, com o código para checar cada uma.\n\n{selection}",
    ),
    (
        "virar-issue",
        "Escrita",
        "Virar issue",
        "Transforme este texto em uma issue clara: título, contexto, problema, critério de aceite em lista e dúvidas em aberto.\n\n{selection}",
    ),
    (
        "traduzir",
        "Escrita",
        "Traduzir PT ↔ EN",
        "Traduza o texto abaixo entre português e inglês (o que não for o idioma original), mantendo o tom técnico e os termos de código sem tradução.\n\n{selection}",
    ),
];

/// Prompts the starter library stars.
const STARTER_FAVORITES: [&str; 4] = [
    "explicar-erro",
    "revisar-diff",
    "escrever-testes",
    "planejar",
];

fn starter_prompts() -> Vec<Prompt> {
    STARTER
        .iter()
        .map(|&(id, context, title, text)| Prompt {
            id: id.to_owned(),
            title: title.to_owned(),
            text: text.to_owned(),
            context: context.to_owned(),
            favorite: STARTER_FAVORITES.contains(&id),
            submit: false,
        })
        .collect()
}

/// One repository the quick-ask window can answer questions about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuickAskRepo {
    /// Name shown in the repository picker.
    pub name: String,
    /// Path the assistant runs in, as the launcher sees it (inside WSL when
    /// the launcher is `wsl.exe`).
    pub path: String,
}

/// Settings for the quick-ask window ([`Action::QuickAsk`] and
/// [`Action::RepoAsk`]).
///
/// [`Action::QuickAsk`]: crate::binding::Action::QuickAsk
/// [`Action::RepoAsk`]: crate::binding::Action::RepoAsk
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuickAskConfig {
    /// The Claude Code model alias or name passed to `claude --model`.
    #[serde(default = "default_model")]
    pub model: String,
    /// The command line a shell command is appended to. The default runs a
    /// login shell inside WSL on Windows and a login shell elsewhere, so the
    /// `claude` command is on `PATH`.
    #[serde(default = "default_launcher")]
    pub launcher: Vec<String>,
    /// Repositories offered by the window's repository mode.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repos: Vec<QuickAskRepo>,
}

impl QuickAskConfig {
    /// Whether every field holds its default, so the section can be omitted.
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl Default for QuickAskConfig {
    fn default() -> Self {
        Self {
            model: default_model(),
            launcher: default_launcher(),
            repos: Vec::new(),
        }
    }
}

fn default_model() -> String {
    "opus".to_owned()
}

fn default_launcher() -> Vec<String> {
    if cfg!(target_os = "windows") {
        ["wsl.exe", "-e", "bash", "-lic"].map(str::to_owned).to_vec()
    } else {
        ["bash", "-lic"].map(str::to_owned).to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt(id: &str, context: &str, title: &str, text: &str) -> Prompt {
        Prompt {
            id: id.to_owned(),
            title: title.to_owned(),
            text: text.to_owned(),
            context: context.to_owned(),
            favorite: false,
            submit: false,
        }
    }

    #[test]
    fn starter_library_is_valid() {
        let starter = PromptLibrary::starter();
        PromptLibrary::new(starter.prompts().to_vec()).expect("starter prompts are valid");
        assert!(starter.prompts().iter().any(|prompt| prompt.favorite));
    }

    #[test]
    fn duplicate_ids_are_rejected() {
        let one = prompt("a", "", "A", "text");
        assert_eq!(
            PromptLibrary::new(vec![one.clone(), one]),
            Err(PromptLibraryError::DuplicateId("a".into()))
        );
    }

    #[test]
    fn render_replaces_both_placeholders() {
        let p = prompt("a", "", "A", "sel={selection} clip={clipboard}");
        assert!(p.uses_selection() && p.uses_clipboard());
        assert_eq!(p.render("S", "C"), "sel=S clip=C");
    }

    #[test]
    fn library_round_trips_through_toml() {
        #[derive(Serialize, Deserialize)]
        struct Doc {
            prompts: PromptLibrary,
        }
        let doc = Doc {
            prompts: PromptLibrary::starter(),
        };
        let text = toml::to_string(&doc).expect("serialize");
        let back: Doc = toml::from_str(&text).expect("deserialize");
        assert_eq!(back.prompts, doc.prompts);
    }
}
