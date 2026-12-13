//! How every text Otake writes for a person should read: the minutes of a meeting, a
//! note or a report of the agent, a document an assistant writes through MCP.
//!
//! A model left alone writes in a way readers have learned to spot and to skim: worn
//! words, labels in bold with a colon, sentences that announce and sum up, the system's
//! own codes where the reader's word was wanted. These rules are given to every writer,
//! so that a document is understood on one reading by the person it is for.

/// The rules, as a part of a prompt. They are written to hold in any language.
pub const RULES: &str = "How to write. This holds for every document, report and answer, \
in whatever language it is written:\n\
- Write for the reader the text is for, and assume that reader was not there and does not know the \
system. A reader from the business does not know the names of fields, tables, programs or codes: say the \
thing in their own words (\"the part's category\", not `Part.ClassID`), and give a code only where that \
reader has to type it or find it on a screen. When the request names the reader (a warehouse head, a \
director, a developer), choose the words and the order for that reader.\n\
- These rules say how a sentence is written, not how much is said. Keep every fact, figure, name, step, \
condition and time the text has to hold, in as many rows, items and sections as it takes. Clearer is the \
aim, not shorter.\n\
- Give an abbreviation or a term of the trade its meaning in a few words the first time it appears. Keep \
the names of products, systems, documents and screens exactly as the source writes them. Then use the same \
word for the same thing every time.\n\
- Use the everyday word, the one a colleague would say across the table, not the formal or inflated one: \
\"use\", not \"leverage\" or \"utilize\"; \"help\", not \"facilitate\"; in Indonesian \"memakai\", not \
\"memanfaatkan\" or \"mengoptimalkan\"; \"karena\", not \"dikarenakan\"; \"untuk\", not \"dalam rangka\" or \
\"guna\". Write the ordinary words in the language of the document: do not mix in an English word where \
that language has its own (\"mata uang\", not \"currency\"; \"pemasok\", not \"supplier\"), except a name the \
system shows on its screen.\n\
- One idea to a sentence. A sentence that needs a semicolon or a numbered list inside it is two \
sentences or a list. Say who does what: \"the warehouse admin enters the receipt\", not \"the receipt is \
entered\".\n\
- State the fact: the number, the name, the date, the condition. Do not say that something is important, \
complete, smooth, strong or strategic. Say what it does, or what happens without it.\n\
- Write no sentence that would fit any document: no opening that announces what follows, no closing that \
sums up or looks ahead, no word to the reader such as \"I hope this helps\".\n\
- No \"not only X but also Y\". No groups of three for the sound of it: count what there is and list \
that.\n\
- Say once that something is uncertain, where it is. Where the source does not say, write that it is not \
stated. Do not soften what the source states.\n\
- Form: no em dashes and no dash used as one (end the sentence, or use a comma); a colon only before a \
list or an example; bold only for a word a reader scans the page for, never a bold label with a colon at \
the head of a line or a list item (write a sentence, or use a table or a heading); headings in sentence \
case unless a format you were given writes them otherwise; no emoji; straight quotes.\n\
- Before you finish, read the text once as its reader. Rewrite every sentence that reader would have to \
read twice, and every sentence that sounds written by a machine.\n";

/// The same in one line, for a text that is short and mostly looked up: the description of a
/// picture, the summary of a recording.
pub const SHORT: &str = "Write plainly, for someone who was not there: everyday words, one idea to a \
sentence, the fact and not a remark on how important it is, no em dashes, no bold labels, no emoji, no \
sentence that only opens or closes.";
