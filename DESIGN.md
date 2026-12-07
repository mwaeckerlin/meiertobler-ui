# meiertobler-ui: visual design

For developers changing the interface, its shared components or stylesheets. These rules define the required presentation and interaction. [FEATURES.md](FEATURES.md) specifies the functions; [README.md](README.md) explains their use.

## Shared components

Keep reusable markup, styles and behaviour in `crates/ui-kit`. Application pages in `crates/frontend` provide their data, routes and content. Load `ui-kit.css` before the application stylesheet. Extend the existing component for another supported case instead of copying its implementation.

Use semantic HTML and ordinary document elements. Give fields visible labels, set the document language and provide accessible names for controls and images. Keep structure in markup and presentation in the stylesheet.

## Hierarchy

Make the main task and its next action easy to find. Use position, alignment and spacing to group related content. Give one action the strongest emphasis; secondary actions and explanations remain subordinate. Use the accent colour for primary actions and active navigation, and consistent icons for controls and status. Show the actual heating/cooling circuits and other consumers directly, with unassigned energy visible separately. Make their amounts and the total easy to compare. Distinguish an unknown circuit share from zero consumption, and give values more prominence than explanatory labels.

Use at most three font sizes throughout the interface, including charts:

| Level | Use |
| --- | --- |
| Body | readings, controls and explanatory text |
| Small | supporting labels, units, chart labels and notes |
| Emphasis | the page title or a value that needs priority |

Define these levels as named factors of the browser's base font size. Existing size tokens must resolve to these levels; a new token must not introduce a fourth size. Keep text readable after chart scaling. Wider windows provide more space for content, not larger type. Preserve the user's root font size.

Use the system font stack. Any additional font must be served by the application. Reserve weight 600 for headings and information that needs emphasis; use normal weight for explanations and help text. A label must not dominate its value. Avoid decorative capitals and repeated bold labels.

Use body line height as the spacing base. Derive a small set of named spacing steps from it. A heading needs at least three times as much space above as below, and more separation from preceding content than two paragraphs need. Each gap has one owner; neighbouring margins must not accumulate. Construct baselines and edges from shared layout definitions. Do not use negative spacing or compensation offsets to correct misalignment.

## Layout

Use relative units such as `rem`, `em` and container-relative units for fonts, spacing, icons, borders, radii and layout dimensions. Define the values through a small set of shared tokens. Size text-related elements from the font and larger areas from their container. Keep icon dimensions relative to adjacent text. A pixel-unit exception requires a framework constraint documented in a code comment.

Use the available width without large empty areas. The header and main content have the same small gutter in `rem`; do not make the margin a percentage of the window. Cards fill their rows, charts fill their containers, and related settings can use adjacent columns.

Keep text lines readable, approximately 45–90 characters where practical. Use columns or a different arrangement when content needs more space. A short form still needs appropriately sized fields; full page width does not require every field to span the page. The login form remains a compact centred panel.

Use named, commented breakpoints when an arrangement no longer fits. Adapt the columns to the content and available width while preserving reading and keyboard order. Retain paired compact readings where both remain readable; stack larger charts and forms as needed. Keep controls visible and recalculate chart geometry when crossing a breakpoint. Do not solve overflow by reducing text below the shared size levels.

Wrap long names, translations and messages. Use language-aware hyphenation where appropriate. User names, values, errors and actions must remain fully available; do not hide important information behind clipping or an ellipsis. Reserve horizontal scrolling for data that genuinely needs it, such as a wide comparison table.

Use headings and space for ordinary groups. A border, background panel, shadow or strong colour must distinguish something that needs particular attention. Interactive surfaces are the exception: use `--elevation-rest` for the shadow of a control at rest, an inset shadow while pressed, and `--elevation-panel` for a panel above the page. Each framed area beyond one in the visible view needs a specific functional reason. Do not frame every group or nest decorative frames. Reuse the same border, radius and transition tokens wherever that treatment is needed.

## Colour and state

Define colours in two layers. The palette contains literal colour values. Semantic roles describe their use, such as `--page`, `--surface`, `--text`, `--text-quiet`, `--accent`, `--line`, `--reference` and state colours. Component selectors use role tokens only. Define derived colours once from the palette.

Provide matching roles for light and dark themes. When a theme redefines a role, also redefine dependent tokens in that context and apply the appropriate foreground and background. Confirm the actual computed colours in the browser.

Maintain at least 4.5:1 text contrast in both themes, including chart labels, table headings, disabled explanations and help. Communicate state with text or a recognisable symbol as well as colour. Use inline SVG or the application's icon assets, with an accessible name; do not use icon fonts or substitute Unicode symbols for controls.

Use a state attribute such as `data-state` for a value, row or indicator. Classes that style message boxes belong to messages, not to a dot or table cell. The component determines its shape; the state determines its colour.

Distinguish normal, information, warning, error, loading, empty and unavailable states. A failed, unfinished or stale fault read must never appear as a current all-clear result. Mark stale fault or connection data and show its last update. Keep missing measurements separate from zero, and projections separate from recorded values. A grid blocking signal describes a controller report, not proof that the heat pump has stopped.

## Navigation and controls

Keep the wide header on one aligned baseline, with product identity, navigation, status and account actions in consistent positions. Switch to an intentional compact arrangement before translated labels or controls collide; any additional row must have deliberate groups and alignment. Choose the header arrangement by measuring its contents at the current width, language and display level: one row with page links, one row with «Menü», or two rows with «Menü» and the brand above the status and account controls. The order of the document is the order on the screen. Keep navigation, language choice, status and account actions reachable in every arrangement. Keep words intact in button labels and control captions. Show a long user name in full in the account menu while keeping its header trigger compact. Mark the current page and the component group containing it.

Display levels control detail, not permissions. Keep every supported setting reachable through a clearly labelled action. Language, display level and sign-out remain accessible from the account menu at every level.

Actions must look operable. Use the same control for the same action on every page. Provide visible hover, focus, pressed and disabled states. Make pointer targets large enough for touch, and provide buttons for arranging cards without dragging. Use one shared implementation for formatting, value conversion and validation.

Keyboard order follows the visual reading order. Menus and dialogs must open, operate and close by keyboard. Move focus into a dialog when it opens, contain focus in a modal dialog and return it to its opener on closing. Escape and outside-click handling must suit the component without discarding an unrelated edit.

Keep controls stable while data loads or refreshes. Prevent layout jumps, flashing headings and actions moving under the pointer. Motion must help the operation and respect reduced-motion preferences.

## Tables and numbers

Use actual table or grid columns, shared by every row. Align text to the left and numbers to the right. Align decimals on their separator with consistent precision and tabular figures. Align units separately from amounts. Table headings follow the alignment of their columns.

At narrow widths, stack suitable table rows with their field names. Preserve each value's relationship to its datapoint, range, editor and error. A change record must retain its time, component, user and changed value. Keep dates intact where possible and allow longer time ranges to wrap within their cell.

## Charts

Place the full-width plot directly after its title. Full series names, colour markers, last values and units stand below it. An open Data series selection shows that information once in its controls; a closed selection retains a compact view of names and values. Hover and keyboard focus identify the related curve. Keep compact numeric endpoint values inside the plot where they fit, separate overlaps and connect displaced values to their line. Names consume no separate SVG column. Keep full names in tooltips and tables. Group each series switch, marker, name and value into one control. Wrap long names and let long selection lists scroll within their own area. Use the same colour for a series in every representation.

Keep every required series and its data available. User choices take priority over automatic simplification. A hidden or combined line retains its individual table values and a clear action to show it. Preserve measurement gaps, recorded minima and maxima, reference limits, projections and uncertainty information.

Only classify recorded series as unchanged under the coverage and equality rules in F30 of [FEATURES.md](FEATURES.md). A single reading, a gap or changed aggregate extrema must not imply constancy. Use named dashed references for qualifying series. List references outside the measured range below the chart and provide Show all limits. Include all requested references in the scale when that action is selected.

Combine similar hot water curves only under the documented paired-reading criterion and configured temperature threshold. Name both sensors, explain the criterion and provide Show separately. Keep both readings in the tooltip and table.

Keep room targets selectable even when initially hidden. Explain a changed target with its old and new values and observed time. Group unchanged timeline states in an expandable list while retaining every state in the table.

For stacked charts, show each series name, unit and total clearly. Distinguish projected amounts with a dashed pattern as well as colour. Positive and negative values must remain readable on their respective sides of zero. Preserve incomplete-price notices and the qualification of estimates; a model range must not imply a guaranteed outcome.

Chart labels use the shared font sizes at their actual rendered size. Measure each card and its base font; a window breakpoint alone cannot establish the space available to one of three cards. Adapt the drawing and tick density to that content width. Keep tooltips inside the card and let their full names wrap. State labels use the same card-based layout rule. Preserve pointer interaction, open disclosures and selected series during updates and resizing. In print, keep chart content together where it fits, expand selection lists and omit transient pointer tooltips. Verify actual text size and clipping in the rendered browser and paper output.

## Forms and messages

Keep Download in the same place before, during and after an export. Disable the button from the first click through transfer. Show which operation is running beside it. Use a determinate progress bar when the service reports a total and a named waiting state while the total is unknown. A returning user can follow the same job on System.

Put series search beside the chart builder's choices. Keep the selections when a search changes, show how many more series fit, and keep the action to add the chart within reach even when the installation has a long list of sensors.

Group fields by the user's task. Keep labels, ranges, units and relevant help beside the control. A placeholder supplements a label. Give fields enough space for valid values and local decimal formats.

Use one Save action for each local-settings form. Combine its server-recorded field changes in one change-log entry. Device settings retain their individual write confirmation and result. Use compact Edit and History controls beside device values. Keep display-level guidance and last-change details in help or a disclosure.

Make the primary action recognisable and explain why an action is unavailable. Save remains inactive while an edited device value equals its current value. Confirmation shows the actual old and proposed values. Keep distinct controls for saving, cancelling and restoring defaults.

Customization edits a draft. Save reports the actual persistence result; failure keeps the draft and entered values available for correction or retry. Cancel discards only that draft. Restoring an overview changes its arrangement, not device settings, tariffs or recorded data. State clearly whether the view is stored for the sign-in or only in this browser.

Messages explain the measured cause and what the user can do next. Use the customer's terms, expand unfamiliar abbreviations and name the relevant control or setting. Keep validation errors beside their field. Separate fault reports, connection failures, unavailable data and failed saves so one successful operation cannot hide another failure.

## Help

Keep the manufacturer's name for each datapoint. In tables, show the full meaning of abbreviations next to the name so it can be read on a touchscreen or in print. Keep the expansion available on hover as well.

Help uses normal body text, independent of its triggering label. Show the subject as a short heading, followed by paragraphs or lists. Put the answer and practical action first. Link directly to a relevant setting when possible. Keep longer explanations behind More, with the complete information available.

Position popovers inside the viewport, above or below their trigger as space permits. Keep the heading and close control visible, allow long contents to scroll within the panel, and preserve keyboard access. Beginner may show the first block with More; Expert may add the datapoint number, page in the manufacturer's document and data type.

### Text format

Help dictionary values are plain text. `ui_kit::help::blocks` and `inlines` parse them; `Help` renders paragraphs and lists. The application resolves typed links through `HelpLinks` in `widgets.rs`.

- An empty line (`\n\n`) separates blocks.
- Lines beginning with `- ` form list items. Trim lines and omit empty items. A negative number without the following space, such as `-5K`, remains text.
- Other lines form a paragraph; line breaks inside it become spaces. A value without line breaks is one paragraph.
- Escape text when rendering it. Dictionary values must not introduce HTML markup.

### Typed links

| Token | Target |
| --- | --- |
| `[[dp:<number>]]` | the named writable datapoint on the same component page |
| `[[page:<name>]]` | a supported page using its translated navigation name |

Datapoint links respect the installed component, its write capability and status-416 refusals known in the session. An unavailable or read-only target appears by name without a link; without component context, show its number. Supported page names are `overview`, `temperature`, `changes`, `errors`, `system` and `settings`, defined by `i18n::HELP_PAGES`.

Build destinations below `BASE_PATH`. A datapoint link uses `#dp-<number>`, brings the row into view, highlights it for two seconds and focuses its editor. In circuit help, `[[page:temperature]]` opens that circuit at `temperature#shift-<subsystem>-<instance>` and highlights the section. The target must be usable at the selected display level or offer the required level change.

Unknown tokens remain literal text, and dictionary validation must reject unsupported tokens. Keep parser checks and browser checks aligned with the actual translated names and block structure, including `helpParts` in `tests/e2e/help.ts`.

## Verification

Use all effective formats from the canonical `webdesign-scanner/src/viewports.ts` catalogue, retaining device scale, touch and mobile emulation. Include desktop partial widths and both sides of each affected breakpoint. Cover all four supported languages with realistic long navigation labels and user names, both themes, open and closed navigation, status and account menus, empty and full views, and loading, failure and recovery states. Capture the full document and inner scroll areas. Include the supported print outputs in A3, A4, A5 and US Letter, portrait and landscape, with an image of every page.

Record source and build identities, the target URL, viewport or paper format, language, theme, state and image path for each capture. Compare changed views with the accepted baseline under matching settings. Open and read every required image at a readable scale; measurements support the judgement. Check computed styles, reading order and keyboard operation. Observe complete opening, loading, completion, failure and recovery transitions in the browser. Verify visual presentation and functional behaviour separately.
