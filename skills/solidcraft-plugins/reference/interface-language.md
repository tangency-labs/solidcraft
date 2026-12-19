# The interface language

Call `control.locale()` to write an import report, messages or dialog patches in the language of
SolidCraft's interface. It returns a BCP 47 tag (`en`, `de`, `pt-BR`), the same in the options
dialog's hook and in the import, with or without that dialog; `en` when there is no interface,
as from the command-line tool. Try the whole tag, then its language alone, then your default;
never fail on a tag you don't know. The call spends no host call. The additive function keeps
`control@0.2.0`; older components still run unchanged. Regenerate bindings from the current WIT
to call it.
