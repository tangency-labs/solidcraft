import UIKit
import Vision
import XCTest

/// Drives the installed Rust application through UIKit. Semantic controls are
/// verified through the native AccessKit tree; canvas geometry uses screenshot pixels.
final class SolidCraftUITests: XCTestCase {
    private var app: XCUIApplication!
    private var runID = ""
    private var lastText = ""
    private var nativeDiagnostics = ""

    private struct VisibleText {
        let value: String
        let frame: CGRect
    }

    private enum TestFailure: Error {
        case visibleState(String)
    }

    override func setUpWithError() throws {
        continueAfterFailure = false
        runID = UUID().uuidString
        XCUIDevice.shared.orientation = .landscapeLeft
        let bundleID = ProcessInfo.processInfo.environment["SOLIDCRAFT_UI_TEST_BUNDLE_ID"]
            ?? "io.solidcraft.ipad.uitest"
        app = XCUIApplication(bundleIdentifier: bundleID)
        try launch(sample: true)
    }

    override func tearDownWithError() throws {
        if app != nil {
            attachScreenshot("Final UIKit state")
            app.terminate()
        }
    }

    override func record(_ issue: XCTIssue) {
        if app != nil {
            attachScreenshot("Failure: \(issue.compactDescription.prefix(100))")
            let text = XCTAttachment(string: lastText)
            text.name = "Last screenshot OCR"
            text.lifetime = .keepAlways
            add(text)
            let accessibility = XCTAttachment(string: app.debugDescription)
            accessibility.name = "Native accessibility hierarchy at failure"
            accessibility.lifetime = .keepAlways
            add(accessibility)
            let controls = XCTAttachment(string: nativeDiagnostics)
            controls.name = "Native control reachability"
            controls.lifetime = .keepAlways
            add(controls)
        }
        super.record(issue)
    }

    func test01SampleRemainsInteractiveAcrossNativeRotation() throws {
        let landscapeTitle = try waitForText("Sample Plate", region: header)
        XCTAssertTrue(screenFrame.width > screenFrame.height)
        XCTAssertTrue(header.contains(landscapeTitle.frame))
        _ = try nativeButton("Model", region: ribbon)
        attachScreenshot("Sample in landscape")

        XCUIDevice.shared.orientation = .portrait
        try waitForState("UIKit rotates to portrait") { self.screenFrame.height > self.screenFrame.width }
        let portraitTitle = try waitForText("Sample Plate", region: header)
        XCTAssertTrue(header.contains(portraitTitle.frame))
        _ = try nativeButton("Model", region: ribbon)
        try setInputMode("Finger")
        try assertInputMode("Finger")
        attachScreenshot("Portrait workspace responds to a finger tap")

        XCUIDevice.shared.orientation = .landscapeLeft
        try waitForState("UIKit rotates back to landscape") { self.screenFrame.width > self.screenFrame.height }
        _ = try waitForText("Sample Plate", region: header)
        try assertInputMode("Finger")
        try setInputMode("Pencil")
        try assertInputMode("Pencil")
    }

    func test02EmptySketchFinishReturnsToModelAndRemovesTheEmptySketch() throws {
        try blankSketch()
        try nativeButton("Finish Sketch").tap()
        try showBrowser()
        try waitForTextToDisappear("(editing)", region: browser)
        _ = try nativeButton("Model", region: ribbon)
        _ = try revealTool("Create Sketch")
        try showBrowser()
        _ = try waitForText("Origin", region: browser)
        // finish_model_edit removes an empty sketch created through the UI.
        // This is intentionally different from a script-created empty sketch.
        try waitForTextToDisappear("Sketch1", region: browser)
        attachScreenshot("Finishing an empty UI sketch returns to Model without an empty feature")
    }

    func test03FingerDragDrawsAnAxisAlignedRectangleAndHeaderUndoRedoRestoresIt() throws {
        try blankSketch()
        try setInputMode("Finger")
        try assertInputMode("Finger")
        try tapRibbonTool("Rectangle")
        try waitForKeyboard(visible: false)
        let rectangle = drawingRectangle
        let before = try rectangleEdgeCoverage(rectangle)
        XCTAssertLessThan(before.min() ?? 1, 0.25, "The empty canvas must not already contain the expected rectangle")
        coordinate(rectangle.origin).press(forDuration: 0.1, thenDragTo: coordinate(CGPoint(x: rectangle.maxX, y: rectangle.maxY)))
        XCTAssertFalse(softwareKeyboardVisible(), "Dragging a rectangle must not autofocus temporary dimensions and open the keyboard")
        try waitForRectangle(rectangle, present: true)
        attachScreenshot("Four axis-aligned edges at the finger drag endpoints")
        try performHistory("Undo")
        try waitForRectangle(rectangle, present: false)
        try performHistory("Redo")
        try waitForRectangle(rectangle, present: true)
        try assertSketchOpen()
    }

    func test04SoftwareKeyboardReturnCommitsADimensionWithoutLeavingTheSketch() throws {
        try openRectangleDimension()
        try tapSoftwareKeys("25")
        try tapSoftwareReturn()
        try assertCommittedDimension("25")
        attachScreenshot("Software Return committed 25 and kept the sketch open")
        // Editing an existing value follows parameters.change, including its
        // off-thread rebuild path, rather than creating another dimension.
        try tapRibbonTool("Dimension")
        let value = try waitForDimension("25")
        coordinate(CGPoint(x: value.frame.midX, y: value.frame.midY)).doubleTap()
        try showSystemKeyboardFromNumberPad()
        try tapSoftwareKeys("27")
        _ = try nativeDimensionValue("27")
        try tapSoftwareReturn()
        try assertCommittedDimension("27")
        attachScreenshot("Software Return changed the existing dimension to 27 and kept the sketch open")
    }

    func test05CornerCancelDiscardsEditedDimensionWithoutLeavingTheSketch() throws {
        try openRectangleDimension(systemKeyboard: false)
        try nativeButton("Clear").tap()
        try nativeButton("2").tap()
        try nativeButton("5").tap()
        _ = try nativeDimensionValue("25")
        XCTAssertFalse(softwareKeyboardVisible(), "The app number pad edits without opening UIKit's keyboard")
        attachScreenshot("The touch number pad entered 25 without a system keyboard")
        try nativeButton("Enter").tap()
        try assertCommittedDimension("25")
        // A second tap of the active command ends the tool, allowing a real
        // finger double-tap on the displayed dimension to reopen its editor.
        try tapRibbonTool("Dimension")
        let value = try waitForDimension("25")
        coordinate(CGPoint(x: value.frame.midX, y: value.frame.midY)).doubleTap()
        try showSystemKeyboardFromNumberPad()
        try tapSoftwareKeys("39")
        _ = try nativeDimensionValue("39")
        attachScreenshot("Uncommitted dimension preview before corner Cancel")
        try nativeButton("Cancel").tap()
        try waitForKeyboard(visible: false)
        _ = try waitForDimension("25")
        try assertSketchOpen()
        let rows = try recognizeText(in: canvas)
        XCTAssertFalse(rows.contains {
            normalizedText($0.value).range(of: "^39(?:[.,]0+)?\\s*(?:mm)?$", options: .regularExpression) != nil
        })
        attachScreenshot("Corner Cancel restored 25 and kept the sketch open")
    }

    func test06DockedSoftwareKeyboardKeepsTheDimensionEditorVisibleAfterRotation() throws {
        try openRectangleDimension()
        try tapSoftwareKeys("31")
        XCUIDevice.shared.orientation = .portrait
        try waitForState("The keyboard and editor rotate to portrait") { self.screenFrame.height > self.screenFrame.width }
        try waitForKeyboard(visible: true)
        let editor = try nativeElement("Dimension: d1")
        let value = try nativeDimensionValue("31")
        XCTAssertGreaterThan(keyboard.frame.height, 150, "This test requires the docked UIKit keyboard")
        XCTAssertLessThan(editor.frame.maxY, keyboard.frame.minY, "The inline editor must remain above the docked keyboard")
        XCTAssertLessThan(value.frame.maxY, keyboard.frame.minY, "The edited value, not only its label, must remain visible")
        attachScreenshot("Inline dimension remains visible above the rotated UIKit keyboard")
        try tapSoftwareReturn()
        try assertCommittedDimension("31")
    }

    func test07LongFingerHoldOpensTheSketchMenuAndItsUndoRemovesGeometry() throws {
        try drawRectangle()
        try tapRibbonTool("Rectangle")
        let rect = drawingRectangle
        let heldEdge = CGPoint(x: rect.midX, y: rect.minY)
        XCTAssertTrue(try rectangleEdgeCoverage(rect, selectedOnly: true).allSatisfy { $0 < 0.25 },
                      "The rectangle starts without a selected edge")
        // The shared Finger-mode contract arms Select Other at 0.5 s and opens
        // it on lift. Choosing the named curve must select that actual edge.
        coordinate(heldEdge).press(forDuration: 0.9)
        let selectTitle = try waitForText("Select Other", region: canvas)
        let selectPopup = CGRect(x: selectTitle.frame.minX - 12, y: selectTitle.frame.minY - 12,
                                 width: 300, height: 350).intersection(canvas)
        var line: VisibleText?
        try waitForState("Select Other offers a rectangle edge") {
            guard let rows = try? self.recognizeText(in: selectPopup) else { return false }
            line = rows.first {
                self.normalizedText($0.value).range(of: "^[^\\p{L}\\p{N}]*Line\\s+[1-4]$",
                                                    options: [.regularExpression, .caseInsensitive]) != nil
            }
            return line != nil
        }
        guard let line else { throw TestFailure.visibleState("Rectangle edge in Select Other") }
        coordinate(CGPoint(x: line.frame.midX, y: line.frame.midY)).tap()
        try waitForTextToDisappear("Select Other", region: selectPopup)
        try waitForState("The chosen top edge is selected without selecting the other three edges") {
            guard let selected = try? self.rectangleEdgeCoverage(rect, selectedOnly: true) else { return false }
            return selected[0] > 0.7 && selected.dropFirst().allSatisfy { $0 < 0.25 }
        }
        attachScreenshot("Finger hold selected the named rectangle edge through Select Other")

        // A context menu over geometry selects that geometry again. Use a
        // verified empty spot for the general sketch menu and its Undo action.
        let empty = CGPoint(x: rect.minX - 40, y: rect.maxY + 40)
        coordinate(empty).tap()
        try waitForState("The empty canvas tap clears the selected edge") {
            guard let selected = try? self.rectangleEdgeCoverage(rect, selectedOnly: true) else { return false }
            return selected.allSatisfy { $0 < 0.25 }
        }

        // Pencil mode reserves finger drags for navigation and opens the iPad
        // context menu on a still finger hold. Its Undo remains a real action.
        try setInputMode("Pencil")
        try assertInputMode("Pencil")
        coordinate(empty).press(forDuration: 0.9)
        // Full-size touch rows can make this menu taller than 600 points.
        // Include the remaining safe screen area and scroll the real menu to Undo.
        let menuBounds = screenFrame.insetBy(dx: 0, dy: 32)
        let title = try waitForText("Repeat 2-Point Rectangle", region: menuBounds)
        let popup = CGRect(x: title.frame.minX - 12, y: title.frame.minY - 12,
                           width: max(280, title.frame.width + 90),
                           height: menuBounds.maxY - title.frame.minY + 12).intersection(menuBounds)
        _ = try waitForText("Sketch Dimension", region: popup)
        attachScreenshot("A long UIKit finger hold opened the shared sketch context menu")
        try revealNativeElement("Undo", scrolling: popup).tap()
        try waitForTextToDisappear("Repeat 2-Point Rectangle", region: popup)
        try waitForRectangle(rect, present: false)
        try performHistory("Redo")
        try waitForRectangle(rect, present: true)
        try assertSketchOpen()
        attachScreenshot("Context-menu Undo removed all four edges and header Redo restored them")
    }

    func test08PreferencesPageAndScrollingRemainOperableAfterRotation() throws {
        try openPreferences()
        let preferences = try waitForText("Preferences")
        let sidebar = CGRect(x: preferences.frame.minX - 12, y: preferences.frame.maxY + 8,
                             width: 180, height: screenFrame.height - preferences.frame.maxY - 100)
        try nativeElement("Sketch", region: sidebar).tap()
        _ = try nativeElement("Snapping and guides")
        XCUIDevice.shared.orientation = .portrait
        try waitForState("Preferences rotates to portrait") { self.screenFrame.height > self.screenFrame.width }
        let heading = try nativeElement("Snapping and guides")
        let headingFrame = heading.frame
        let footer = try nativeButton("Cancel")
        let bounds = screenFrame
        let start = CGPoint(x: min(headingFrame.minX + 200, bounds.maxX - 60), y: footer.frame.minY - 45)
        let end = CGPoint(x: start.x, y: max(headingFrame.maxY + 30, start.y - 250))
        coordinate(start).press(forDuration: 0.1, thenDragTo: coordinate(end))
        try waitForState("The Snapping section scrolls out of view") { !heading.isHittable }
        _ = try nativeElement("Drawing")
        attachScreenshot("Preferences scrolls through the Sketch page in portrait")
    }

    func test09SaveAsCancelKeepsTheDocumentAndSaveCanBeReopenedAfterRelaunch() throws {
        try openFileAction("Save As")
        let cancelledPicker = try fileDialogRegion()
        _ = try waitForText("File name", region: cancelledPicker)
        try tapExactText("Cancel", region: cancelledPicker)
        try waitForTextToDisappear("Name file", region: cancelledPicker)
        _ = try waitForText("Sample Plate", region: header)

        try openFileAction("Save As")
        let savedPicker = try fileDialogRegion()
        try tapExactText("Continue", region: savedPicker)
        try waitForTextToDisappear("Name file", region: savedPicker)
        try finishNativeFilesExport()
        _ = try waitForText("Copy saved to Files")
        app.terminate()
        try launch(sample: false)
        try openFileAction("Open")
        let imported = app.cells.matching(NSPredicate(format: "label BEGINSWITH %@", "Sample Plate.sc,")).firstMatch
        XCTAssertTrue(imported.waitForExistence(timeout: 10), "The saved design is listed by the native Files picker")
        XCTAssertTrue(imported.isHittable)
        imported.tap()
        _ = try waitForText("Sample Plate", region: header)
        try showBrowser()
        _ = try waitForText("Plate", region: browser)
        try showBrowser()
        _ = try waitForText("Boss", region: browser)
        attachScreenshot("Saved native sandbox document reopened after process relaunch")
    }

    func test10NativeAccessibilityButtonFinishesTheRealSketch() throws {
        try blankSketch()
        _ = try nativeElement("Sketch1 (editing)", region: browser)
        let finish = app.buttons.matching(NSPredicate(format: "label CONTAINS[c] %@", "Finish Sketch")).firstMatch
        XCTAssertTrue(finish.waitForExistence(timeout: 10), "Finish Sketch must be exposed as a real native accessibility button")
        XCTAssertTrue(finish.isHittable)
        finish.tap()
        try waitForTextToDisappear("Sketch1", region: browser)
        _ = try revealTool("Create Sketch")
        attachScreenshot("Native accessible Finish Sketch button completes the workflow")
    }

    func test11SharePresentsTheNativeSheetAndCancelLeavesTheModelUsable() throws {
        try openFileAction("Share Design Copy")
        // The system extension follows the Simulator's language, independently of
        // SolidCraft's launch locale, and exposes activities as cells on iPadOS.
        let saveToFiles = app.cells.matching(NSPredicate(format: "label IN %@", ["Save to Files", "In Dateien sichern"])).firstMatch
        XCTAssertTrue(saveToFiles.waitForExistence(timeout: 15), "The system share sheet must offer Files")
        attachScreenshot("Native share sheet offers the completed design snapshot")
        // iPad presents a popover. A tap outside it is UIKit's normal cancel gesture.
        coordinate(CGPoint(x: screenFrame.width * 0.1, y: screenFrame.height * 0.8)).tap()
        try waitForState("The share sheet closes") { !saveToFiles.exists }
        _ = try waitForText("Sample Plate", region: header)
        try showBrowser()
        _ = try waitForText("Boss", region: browser)
        try setInputMode("Finger")
        try assertInputMode("Finger")
    }

    func test12BackgroundAndForegroundKeepAnUnsavedFingerSketch() throws {
        try drawRectangle()
        let rectangle = drawingRectangle
        XCUIDevice.shared.press(.home)
        XCTAssertTrue(app.wait(for: .runningBackground, timeout: 10))
        app.activate()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
        try waitForRectangle(rectangle, present: true)
        try assertSketchOpen()
        try performHistory("Undo")
        try waitForRectangle(rectangle, present: false)
        try performHistory("Redo")
        try waitForRectangle(rectangle, present: true)
        attachScreenshot("Scene resume preserves the draft and Undo/Redo history")
    }

    func test13FingerRectangleExtrudesIntoARealFeatureAndUndoRedoRestoresIt() throws {
        try drawRectangle()
        try nativeButton("Finish Sketch").tap()
        try showBrowser()
        try waitForTextToDisappear("(editing)", region: browser)
        try tapRibbonTool("Extrude")
        _ = try nativeElement("Distance")
        try confirmExtrusion()
        try waitForKeyboard(visible: false)
        try revealExtrusionInBrowser()
        attachScreenshot("Finger-drawn rectangle becomes an extrusion")
        try performHistory("Undo")
        try waitForTextToDisappear("Extrude1", region: browser)
        try waitForState("Undo removes the extruded body") {
            !self.app.descendants(matching: .any).matching(NSPredicate(format: "label == %@", "Body1")).firstMatch.exists
        }
        try performHistory("Redo")
        _ = try nativeElement("Extrude1", region: browser)
        _ = try nativeElement("Body1", region: browser)
    }

    func test14NewNativeWindowHasAnIndependentDocumentAndInputMode() throws {
        try drawRectangle()
        try assertInputMode("Finger")
        try openFileAction("New Window")
        _ = try waitForText("Sample Plate", region: header, timeout: 30)
        try showBrowser()
        _ = try waitForText("Boss", region: browser)
        try assertInputMode("Pencil")
        try waitForTextToDisappear("(editing)", region: browser)
        attachScreenshot("Second native scene has its own document and Pencil/Finger state")
    }

    func test15FilesProviderCancelPreservesTheDraftAndAllowsAnotherSave() throws {
        try drawRectangle()
        let rectangle = drawingRectangle
        try openFileAction("Save As")
        let nameSheet = try fileDialogRegion()
        try tapExactText("Continue", region: nameSheet)
        let confirm = nativeExportConfirm
        XCTAssertTrue(confirm.waitForExistence(timeout: 15), "The real Files destination picker appears")
        let cancel = app.navigationBars.buttons["Cancel"].firstMatch
        XCTAssertTrue(cancel.waitForExistence(timeout: 10))
        cancel.tap()
        try waitForState("The Files picker closes") { !confirm.exists }
        try waitForRectangle(rectangle, present: true)
        try assertSketchOpen()
        try openFileAction("Save As")
        let secondNameSheet = try fileDialogRegion()
        try tapExactText("Cancel", region: secondNameSheet)
        try waitForTextToDisappear("Name file", region: secondNameSheet)
        try performHistory("Undo")
        try waitForRectangle(rectangle, present: false)
        try performHistory("Redo")
        try waitForRectangle(rectangle, present: true)
        attachScreenshot("Cancelling Files preserves the draft, its history and subsequent Save As")
    }

    func test16BackgroundCheckpointRecoversAnUnsavedProfileAfterProcessRelaunch() throws {
        try drawRectangle()
        try nativeButton("Finish Sketch").tap()
        try showBrowser()
        try waitForTextToDisappear("(editing)", region: browser)
        XCUIDevice.shared.press(.home)
        XCTAssertTrue(app.wait(for: .runningBackground, timeout: 10))
        app.terminate()
        try launch(sample: false)
        try nativeButton("Recover").tap()
        try showBrowser()
        _ = try waitForText("Sketch1", region: browser)
        try tapText("Sketch1", region: browser)
        try tapRibbonTool("Extrude")
        _ = try nativeElement("Distance")
        try confirmExtrusion()
        try waitForKeyboard(visible: false)
        try revealExtrusionInBrowser()
        attachScreenshot("Recovered unsaved profile remains usable for a real extrusion")
    }

    func test17TouchPasteUsesTheSystemClipboardInTheFocusedDimensionField() throws {
        // Only this isolated Simulator's system clipboard is seeded. The value
        // still has to enter the app through a real, visible UIKit Paste action.
        UIPasteboard.general.setItems([["public.utf8-plain-text": "41"]],
                                     options: [.localOnly: true, .expirationDate: Date().addingTimeInterval(300)])
        try openRectangleDimension()
        try nativeButton("Paste").tap()
        _ = try nativeDimensionValue("41")
        attachScreenshot("Native Paste keeps the dimension field focused with clipboard value 41")
        try tapSoftwareReturn()
        try assertCommittedDimension("41")
        attachScreenshot("Touch Paste inserts system clipboard text and commits the dimension")
    }

    func test18ApiDisclosureAndConsentCanBeReviewedAndRevokedByTouch() throws {
        try openPreferences()
        let preferences = try waitForText("Preferences")
        let profile = try nativeButton("None")
        let bounds = screenFrame
        // The fixed profile selector covers the bottom of the scrolling sidebar.
        // Offscreen sidebar rows can still appear in the native accessibility tree.
        let sidebar = CGRect(x: profile.frame.minX, y: preferences.frame.maxY + 12,
                             width: profile.frame.width, height: profile.frame.minY - preferences.frame.maxY - 12)
        try revealNativeElement("Assistant", scrolling: sidebar).tap()
        let availability = try nativeElement("Show AI features")
        if availability.value as? String == "0" { availability.tap() }
        let content = CGRect(x: sidebar.maxX + 16, y: sidebar.minY,
                             width: min(580, bounds.maxX - sidebar.maxX - 48), height: sidebar.height)
        try revealNativeElement("Add agent…", scrolling: content).tap()
        let editor = app.otherElements.matching(NSPredicate(format: "label == %@", "Add agent")).firstMatch
        try waitForState("The Add agent dialog is visible") { editor.exists && bounds.contains(editor.frame) }
        // Nested egui dialogs currently report incorrect AX hit-testing order.
        // Ground the real touch in visible pixels and assert the resulting form.
        try tapText("API endpoint", region: editor.frame)
        let api = app.descendants(matching: .any).matching(NSPredicate(format: "label == %@", "API endpoint")).firstMatch
        try waitForState("API endpoint is the selected agent kind") { api.value as? String == "1" }

        // Type a reserved, non-resolving endpoint through the real keyboard. Never
        // contact a user's localhost Ollama service or enter an actual credential.
        let endpoint = "https://solidcraft-consent-ui.invalid/v1"
        let url = app.descendants(matching: .any)
            .matching(NSPredicate(format: "label == %@ AND value BEGINSWITH %@", "Base URL", "http")).firstMatch
        try waitForState("The API URL field is visible") { url.exists && editor.frame.contains(url.frame) }
        _ = try waitForText("Base URL", region: editor.frame)
        let old = url.value as? String ?? ""
        XCTAssertFalse(old.isEmpty)
        coordinate(CGPoint(x: url.frame.maxX - 8, y: url.frame.midY)).tap()
        try waitForKeyboard(visible: true)
        app.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: old.count) + endpoint)
        try waitForState("The reserved endpoint is entered through UIKit") { url.value as? String == endpoint }
        try tapSoftwareReturn()
        try waitForKeyboard(visible: false)

        let title = try waitForText("Add agent", region: editor.frame)
        let cancel = try waitForExactText("Cancel", region: editor.frame)
        let body = CGRect(x: editor.frame.minX + 10, y: title.frame.maxY + 10,
                          width: editor.frame.width - 20,
                          height: cancel.frame.minY - title.frame.maxY - 20)
        let disclosure = try revealNativeElement("Destination: \(endpoint)", scrolling: body, prefix: true, requiringHittable: false)
        _ = try waitForText("Destination:", region: disclosure.frame)
        XCTAssertTrue(disclosure.label.contains("messages and conversation history"))
        XCTAssertTrue(disclosure.label.contains("attached images and files"))
        XCTAssertTrue(disclosure.label.contains("model and tool results"))
        XCTAssertTrue(disclosure.label.contains("clear the checkbox and save"))
        XCTAssertTrue(bounds.contains(disclosure.frame), "The complete disclosure stays on screen")
        attachScreenshot("The API disclosure names the reserved destination and shared data")

        let consent = try revealNativeElement("I allow data sharing with this endpoint", scrolling: body, requiringHittable: false)
        _ = try waitForText("I allow data sharing with this endpoint", region: consent.frame)
        XCTAssertEqual(consent.value as? String, "0", "A new endpoint starts without consent")
        XCTAssertTrue(bounds.contains(consent.frame))
        coordinate(CGPoint(x: consent.frame.midX, y: consent.frame.midY)).tap()
        try waitForState("Touch grants endpoint consent") { consent.value as? String == "1" }
        coordinate(CGPoint(x: consent.frame.midX, y: consent.frame.midY)).tap()
        try waitForState("Touch revokes endpoint consent") { consent.value as? String == "0" }
        attachScreenshot("Consent is reachable and unchecked again after two real taps")
        coordinate(CGPoint(x: cancel.frame.midX, y: cancel.frame.midY)).tap()
        _ = try nativeButton("Add agent…")
        try waitForState("Cancel removes the unsaved endpoint dialog") { !editor.exists }
    }

    func test19TouchToolTabsSectionsAndHideRestoreRemainReachable() throws {
        XCTAssertFalse(try nativeButton("Browser").isSelected, "A fresh test run starts with Browser closed")
        XCTAssertFalse(try nativeButton("History").isSelected, "A fresh test run starts with History closed")
        _ = try nativeButton("Hide tools")
        try ensureTools()
        assertTouchTarget(try nativeButton("Model"))
        try railSelector().tap()
        _ = try nativeElement("Tool tabs")
        try nativeButton("Surface").tap()
        XCTAssertEqual(try railSelector().label, "Surface")
        try railSelector().tap()
        try nativeButton("Model").tap()
        XCTAssertEqual(try railSelector().label, "Model")

        let create = try revealSection("Create")
        assertTouchTarget(create)
        create.tap()
        _ = try nativeButton("‹ Create")
        let extrude = try revealTool("Extrude")
        assertTouchTarget(extrude)
        extrude.tap()
        let cancel = try extrudeCancelButtonWithoutProfile()
        try waitForState("Starting a real tool automatically tucks the tool rail") {
            !self.app.buttons.matching(NSPredicate(format: "label == %@", "Hide tools")).firstMatch.exists
        }
        cancel.tap()
        _ = try nativeButton("Hide tools")
        try nativeButton("Hide tools").tap()
        try waitForState("The explicit Hide tools action removes the expanded rail") {
            !self.app.buttons.matching(NSPredicate(format: "label == %@", "Hide tools")).firstMatch.exists
        }
        let tucked = try railSelector()
        assertTouchTarget(tucked)
        tucked.tap()
        _ = try nativeButton("Hide tools")
        attachScreenshot("Model tools can expand a section, start Extrude, hide and restore")

        XCUIDevice.shared.orientation = .portrait
        try waitForState("The tablet tool shell rotates to portrait") { self.screenFrame.height > self.screenFrame.width }
        assertTouchTarget(try railSelector())
        assertTouchTarget(try nativeButton("Hide tools"))
        assertTouchTarget(try revealTool("Extrude"))
        attachScreenshot("The complete touch tool rail remains reachable in portrait")
        for name in ["Browser", "History"] {
            let toggle = try nativeButton(name)
            assertTouchTarget(toggle)
            XCTAssertFalse(toggle.isSelected)
            toggle.tap()
            try waitForState(name + " opens through its bottom button") { toggle.isSelected }
            XCTAssertFalse(app.buttons.matching(NSPredicate(format: "label == %@", "Hide tools")).firstMatch.exists,
                           "The tools do not cover the open panel")
            try railSelector().tap()
            _ = try nativeButton("Hide tools")
            try waitForState("Restoring tools closes " + name) { !toggle.isSelected }
        }
    }

    func test20DocumentSheetAndCommandSearchUseNativeTouchControls() throws {
        let document = try documentButton()
        XCTAssertTrue(document.label.contains("Sample Plate"))
        assertTouchTarget(document)
        document.tap()
        _ = try nativeElement("File")
        assertTouchTarget(try nativeButton("Close"))
        try nativeButton("Close").tap()
        XCTAssertTrue(try documentButton().label.contains("Sample Plate"), "Closing File preserves the document")

        let search = try nativeButton("Search and commands", region: header)
        assertTouchTarget(search)
        search.tap()
        _ = try nativeElement("Search commands")
        // The shared field receives focus from the real Search action. Its
        // AccessKit element need not be classified as UIKit's UITextField.
        try waitForKeyboard(visible: true)
        app.typeText("Extrude")
        var typedField: XCUIElement?
        try waitForState("The typed command query is visible as a native editable value") {
            typedField = self.app.descendants(matching: .any)
                .matching(NSPredicate(format: "value == %@", "Extrude"))
                .allElementsBoundByIndex.first {
                    $0.isHittable && $0.frame.width > 0 && $0.frame.height > 0
                        && self.screenFrame.contains($0.frame) && $0.frame.maxY <= self.keyboard.frame.minY
                }
            return typedField != nil
        }
        guard let field = typedField else { throw TestFailure.visibleState("Native command query") }
        assertTouchTarget(field)
        let resultRegion = CGRect(x: field.frame.minX, y: field.frame.maxY,
                                  width: field.frame.width, height: max(0, keyboard.frame.minY - field.frame.maxY))
        let result = try nativeButton("Extrude", region: resultRegion)
        assertTouchTarget(result)
        result.tap()
        try extrudeCancelButtonWithoutProfile().tap()
        try waitForKeyboard(visible: false)
        XCTAssertTrue(try documentButton().label.contains("Sample Plate"))
        attachScreenshot("A real command-search result opens Extrude and Cancel preserves the sample")
    }

    func test21MenuSideAndAutoHideOptionsChangeTheRealToolRail() throws {
        try ensureTools()
        let left = try railSelector().frame
        XCTAssertLessThan(left.midX, screenFrame.midX)
        try setMenuCheck("Tools on right", enabled: true)
        let right = try railSelector().frame
        XCTAssertGreaterThan(right.midX, screenFrame.midX, "The preference moves the real tool selector to the right")
        assertTouchTarget(try nativeButton("Hide tools"))
        try setMenuCheck("Automatically hide tools", enabled: false)
        try revealTool("Extrude").tap()
        let cancelWithToolsVisible = try extrudeCancelButtonWithoutProfile()
        XCTAssertTrue(app.buttons.matching(NSPredicate(format: "label == %@", "Hide tools")).firstMatch.exists,
                      "Disabling auto-hide retains the expanded rail during a real tool")
        cancelWithToolsVisible.tap()
        try setMenuCheck("Automatically hide tools", enabled: true)
        try revealTool("Extrude").tap()
        let cancelWithToolsHidden = try extrudeCancelButtonWithoutProfile()
        try waitForState("Re-enabling auto-hide tucks the rail during a real tool") {
            !self.app.buttons.matching(NSPredicate(format: "label == %@", "Hide tools")).firstMatch.exists
        }
        cancelWithToolsHidden.tap()
        try setMenuCheck("Tools on right", enabled: false)
        XCTAssertLessThan(try railSelector().frame.midX, screenFrame.midX)
        attachScreenshot("Menu options change side and automatic tool visibility without changing the model")
    }

    func test22FloatingHeaderKeepsFullTargetsAndWorkspaceChoiceAcrossRotation() throws {
        for orientation in [UIDeviceOrientation.landscapeLeft, .portrait] {
            XCUIDevice.shared.orientation = orientation
            try waitForState("The header follows the native orientation") {
                (self.screenFrame.width > self.screenFrame.height) == (orientation == .landscapeLeft)
            }
            let home = try nativeButton("Start page", region: header)
            let document = try documentButton()
            let workspace = try nativeButton("Change workspace", region: header)
            let search = try nativeButton("Search and commands", region: header)
            let menu = try nativeButton("Menu", region: header)
            for control in [home, document, workspace, search, menu] { assertTouchTarget(control) }
            for pair in [(home, document), (document, workspace), (workspace, search), (search, menu)] {
                XCTAssertLessThan(pair.0.frame.maxX, pair.1.frame.minX)
                XCTAssertEqual(pair.0.frame.midY, pair.1.frame.midY, accuracy: 2)
            }
            XCTAssertLessThan(home.frame.minY, 40, "The native status bar and the old app-bar band are hidden")
            _ = try waitForText("Design", region: workspace.frame)
            let undo = app.buttons.matching(NSPredicate(format: "label == %@", "Undo")).firstMatch
            let redo = app.buttons.matching(NSPredicate(format: "label == %@", "Redo")).firstMatch
            XCTAssertTrue(undo.exists && redo.exists)
            XCTAssertGreaterThan(undo.frame.minX, menu.frame.maxX, "History is in its separate card on the right")
            XCTAssertGreaterThan(redo.frame.minX, undo.frame.maxX)
            XCTAssertEqual(undo.frame.midY, home.frame.midY, accuracy: 2)
            workspace.tap()
            _ = try nativeButton("Design")
            _ = try nativeButton("Render")
            try nativeButton("Close").tap()
            XCTAssertTrue(try documentButton().label.contains("Sample Plate"))
            attachScreenshot("Floating document and history cards in \(orientation == .portrait ? "portrait" : "landscape")")
        }
    }

    func test23ComponentChoicesKeepIconToolsAndFullSectionsUsableWithoutPinButtons() throws {
        try openMenu()
        let icons = try nativeElement("Icons only")
        assertTouchTarget(icons)
        icons.tap()
        try nativeButton("Close").tap()
        let sketch = try revealTool("Create Sketch")
        assertTouchTarget(sketch)
        XCTAssertLessThanOrEqual(sketch.frame.width, 52, "The shared icon column keeps a complete touch target")
        attachScreenshot("Wireframe icon column with real command actions")
        try revealSection("Sketch").tap()
        _ = try nativeButton("‹ Sketch")
        let expanded = try revealTool("Create Sketch")
        assertTouchTarget(expanded)
        XCTAssertGreaterThan(expanded.frame.width, 100, "Expanded sections use full-width action rows")
        XCTAssertFalse(app.buttons.matching(NSPredicate(format: "label IN %@", ["Pin tool", "Unpin tool"])).firstMatch.exists)
        attachScreenshot("Full command section without the former pin-button column")
        try nativeButton("‹ Sketch").tap()
        try openMenu()
        try nativeElement("Labels").tap()
        try nativeButton("Close").tap()
        XCTAssertGreaterThan(try revealTool("Create Sketch").frame.width, 100)
        try setMenuCheck("Automatically hide tools", enabled: false)
        try setMenuCheck("Automatically hide tools", enabled: true)
        attachScreenshot("Labelled tools and shared switches remain operable")
    }

    private func assertTouchTarget(_ element: XCUIElement, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(element.isHittable, file: file, line: line)
        XCTAssertGreaterThanOrEqual(element.frame.width, 48, file: file, line: line)
        XCTAssertGreaterThanOrEqual(element.frame.height, 48, file: file, line: line)
        XCTAssertTrue(screenFrame.contains(element.frame), "The complete touch target stays on screen", file: file, line: line)
    }

    private func setMenuCheck(_ label: String, enabled: Bool) throws {
        try openMenu()
        let row = try nativeElement(label)
        assertTouchTarget(row)
        let expected = enabled ? "1" : "0"
        XCTAssertTrue(["0", "1"].contains(row.value as? String ?? ""), "The native menu control exposes its checked state")
        if row.value as? String != expected {
            row.tap()
            try openMenu()
        }
        XCTAssertEqual(try nativeElement(label).value as? String, expected)
        try nativeButton("Close").tap()
    }

    private func revealSection(_ title: String) throws -> XCUIElement {
        try ensureTools()
        let region = try toolRegion()
        let pattern = "^" + NSRegularExpression.escapedPattern(for: title) + "\\s+·\\s+[0-9]+\\s+›$"
        for _ in 0..<10 {
            if let row = app.buttons.matching(NSPredicate(format: "label MATCHES %@", pattern))
                .allElementsBoundByIndex.first(where: { $0.isHittable && region.contains($0.frame) }) {
                return row
            }
            coordinate(CGPoint(x: region.midX, y: region.maxY - 30)).press(forDuration: 0.1,
                thenDragTo: coordinate(CGPoint(x: region.midX, y: region.minY + 35)))
        }
        XCTFail("The tool rail must expose the complete " + title + " section")
        throw TestFailure.visibleState("Tool section " + title)
    }

    /// Scroll the actual visible preferences/dialog body until its native control is reachable.
    /// No test state or egui input is injected; every scroll uses a UIKit drag gesture.
    private func revealNativeElement(_ label: String, scrolling region: CGRect, prefix: Bool = false,
                                     requiringHittable: Bool = true) throws -> XCUIElement {
        let predicate = NSPredicate(format: prefix ? "label BEGINSWITH[c] %@" : "label ==[c] %@", label)
        for _ in 0..<10 {
            if let found = app.descendants(matching: .any).matching(predicate).allElementsBoundByIndex
                .first(where: { $0.exists && (!requiringHittable || $0.isHittable) && region.contains($0.frame) }) {
                return found
            }
            let x = region.midX
            coordinate(CGPoint(x: x, y: region.maxY - 30)).press(forDuration: 0.1,
                thenDragTo: coordinate(CGPoint(x: x, y: region.minY + 35)))
        }
        nativeDiagnostics = "Could not reveal \(label) inside \(region)"
        XCTFail(nativeDiagnostics)
        throw TestFailure.visibleState(label)
    }

    // Screenshot-based canvas assertions use the actual full-screen pixel surface,
    // independently of the accessibility hierarchy's window and overlay bounds.
    private var screenFrame: CGRect {
        screenshotBounds(XCUIScreen.main.screenshot())
    }

    private func screenshotBounds(_ screenshot: XCUIScreenshot) -> CGRect {
        // XCTest PNGs may retain EXIF rotation. Work in upright pixel coordinates
        // for OCR, gesture targeting and raster assertions alike.
        let image = uprightImage(screenshot)
        let scale = UIScreen.main.scale
        let width = CGFloat(image?.width ?? 0) / scale
        let height = CGFloat(image?.height ?? 0) / scale
        return CGRect(x: 0, y: 0, width: width, height: height)
    }

    private func uprightImage(_ screenshot: XCUIScreenshot) -> CGImage? {
        guard let image = UIImage(data: screenshot.pngRepresentation), let raw = image.cgImage else { return nil }
        let sideways: Bool
        switch image.imageOrientation {
        case .left, .right, .leftMirrored, .rightMirrored: sideways = true
        default: sideways = false
        }
        let size = CGSize(width: sideways ? raw.height : raw.width, height: sideways ? raw.width : raw.height)
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        return UIGraphicsImageRenderer(size: size, format: format).image { _ in
            image.draw(in: CGRect(origin: .zero, size: size))
        }.cgImage
    }

    private var header: CGRect {
        let bounds = screenFrame
        return CGRect(x: bounds.minX, y: bounds.minY, width: bounds.width, height: 80)
    }

    // The tablet rail can be on either side. Native roles/names identify its
    // controls; this broad region only excludes the header and bottom strip.
    private var ribbon: CGRect {
        let bounds = screenFrame
        return CGRect(x: 0, y: header.maxY - 20, width: bounds.width, height: bounds.height - header.maxY - 50)
    }

    private var browser: CGRect {
        let bounds = screenFrame
        return CGRect(x: 0, y: header.maxY, width: 300, height: bounds.height - header.maxY - 70)
    }

    private var canvas: CGRect {
        let bounds = screenFrame
        return CGRect(x: 270, y: header.maxY, width: bounds.width - 270, height: bounds.height - header.maxY - 70)
    }

    private var keyboard: XCUIElement {
        let own = app.keyboards.firstMatch
        if own.exists { return own }
        return XCUIApplication(bundleIdentifier: "com.apple.springboard").keyboards.firstMatch
    }

    private func dimensionEditorValueRegion() throws -> CGRect {
        // The mini can place the editor outside the usual canvas bounds. The
        // drag handle over an existing dimension's title takes the hit, so
        // anchor the field to the visible static text.
        let title = "Dimension: d1"
        let labels = app.staticTexts.matching(NSPredicate(format: "label == %@", title))
        let screen = screenFrame
        var region: CGRect?
        try waitForState("Visible native dimension title: \(title)") {
            let bottom = self.softwareKeyboardVisible() ? min(self.keyboard.frame.minY, screen.maxY) : screen.maxY
            let visible = CGRect(x: screen.minX, y: screen.minY, width: screen.width,
                                 height: max(0, bottom - screen.minY))
            for label in labels.allElementsBoundByIndex where label.exists {
                let frame = label.frame
                guard !frame.isEmpty && visible.contains(frame) else { continue }
                region = CGRect(x: frame.minX, y: frame.maxY, width: 240, height: 50).intersection(visible)
                return true
            }
            return false
        }
        guard let region else { throw TestFailure.visibleState(title) }
        return region
    }

    private func nativeDimensionValue(_ value: String) throws -> XCUIElement {
        let region = try dimensionEditorValueRegion()
        var found: XCUIElement?
        // Inspect the native editable value rather than OCR's transcription of
        // the blinking caret (which may turn "31" into "31|").
        try waitForState("Visible native dimension value: \(value)") {
            found = self.app.textFields
                .matching(NSPredicate(format: "value == %@", value)).allElementsBoundByIndex.first { element in
                    let frame = element.frame
                    return !frame.isEmpty && element.isHittable
                        && region.contains(CGPoint(x: frame.midX, y: frame.midY))
                }
            return found != nil
        }
        guard let found else { throw TestFailure.visibleState("Dimension value \(value)") }
        return found
    }

    private var drawingRectangle: CGRect {
        let bounds = screenFrame
        return CGRect(x: bounds.width * 0.43, y: bounds.height * 0.44, width: bounds.width * 0.18, height: bounds.height * 0.14)
    }

    private func documentButton() throws -> XCUIElement {
        let home = try nativeButton("Start page", region: header)
        let workspace = try nativeButton("Change workspace", region: header)
        var found: XCUIElement?
        try waitForState("The header exposes one document button between Home and the workspace") {
            let candidates = self.app.buttons.allElementsBoundByIndex.filter {
                $0.isHittable && self.header.contains($0.frame)
                    && $0.frame.minX >= home.frame.maxX && $0.frame.maxX <= workspace.frame.minX
            }
            found = candidates.first
            return candidates.count == 1
        }
        guard let found else { throw TestFailure.visibleState("Document button") }
        return found
    }

    private func openMenu() throws {
        try nativeButton("Menu", region: header).tap()
        _ = try nativeButton("Close")
    }

    private func openPreferences() throws {
        try openMenu()
        try nativeButton("Preferences").tap()
    }

    private func assertInputMode(_ mode: String) throws {
        try openMenu()
        _ = try nativeButton(mode)
        try nativeButton("Close").tap()
    }

    private func setInputMode(_ mode: String) throws {
        try openMenu()
        let other = mode == "Finger" ? "Pencil" : "Finger"
        if let button = app.buttons.matching(NSPredicate(format: "label ==[c] %@", other))
            .allElementsBoundByIndex.first(where: { $0.isHittable }) {
            button.tap()
            try assertInputMode(mode)
        } else {
            _ = try nativeButton(mode)
            try nativeButton("Close").tap()
        }
    }

    private func performHistory(_ label: String) throws {
        if let button = app.buttons.matching(NSPredicate(format: "label ==[c] %@", label))
            .allElementsBoundByIndex.first(where: { $0.isHittable && self.header.contains($0.frame) }) {
            button.tap()
        } else {
            try openMenu()
            try nativeButton(label).tap()
        }
    }

    private func showBrowser() throws {
        let button = try nativeButton("Browser")
        if !button.isSelected { button.tap() }
        try waitForState("The Browser toggle is selected") { button.isSelected }
    }

    private func openFileAction(_ title: String) throws {
        try documentButton().tap()
        let close = try nativeButton("Close")
        let bounds = screenFrame
        let body = CGRect(x: close.frame.minX, y: header.maxY,
                          width: close.frame.width, height: close.frame.minY - header.maxY)
        let escaped = NSRegularExpression.escapedPattern(for: title)
        let predicate = NSPredicate(format: "label MATCHES[c] %@", "^" + escaped + "(?:…|\\.{3})?$")
        for _ in 0..<12 {
            if let row = app.buttons.matching(predicate).allElementsBoundByIndex.first(where: { $0.isHittable && bounds.contains($0.frame) }) {
                row.tap()
                return
            }
            coordinate(CGPoint(x: body.midX, y: body.maxY - 30)).press(forDuration: 0.1,
                thenDragTo: coordinate(CGPoint(x: body.midX, y: body.minY + 35)))
        }
        XCTFail("The File sheet must offer a reachable " + title)
        throw TestFailure.visibleState("File action " + title)
    }

    private var nativeExportConfirm: XCUIElement {
        // Restrict the query to UIKit's navigation bar. The egui Save toolbar button
        // also exists while the export worker is still preparing the file.
        app.navigationBars.buttons.matching(NSPredicate(format: "label IN %@", ["Export", "Save", "Sichern", "Exportieren"])).firstMatch
    }

    private func finishNativeFilesExport() throws {
        // UIDocumentPicker supplies the real provider UI, including its confirmation.
        let confirm = nativeExportConfirm
        XCTAssertTrue(confirm.waitForExistence(timeout: 15), "Native Files export destination appears")
        // Choose the local test app's folder explicitly; do not rely on a provider's
        // remembered/default destination or an iCloud account being available.
        let local = app.cells["DOC.sidebar.item.On My iPad"]
        XCTAssertTrue(local.waitForExistence(timeout: 10))
        local.tap()
        let folder = app.cells.matching(NSPredicate(format: "label BEGINSWITH %@", "SolidCraft")).firstMatch
        XCTAssertTrue(folder.waitForExistence(timeout: 10))
        folder.tap()
        XCTAssertTrue(app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", "SolidCraft,")).firstMatch.waitForExistence(timeout: 10))
        attachScreenshot("Native Files destination before confirmation")
        XCTAssertTrue(confirm.isHittable)
        confirm.tap()
        var replace: VisibleText?
        try waitForState("Files completes the export or asks to replace the previous test copy", timeout: 15) {
            guard let rows = try? self.recognizeText() else { return false }
            replace = rows.first { self.normalizedText($0.value) == "replace" }
            return replace != nil || rows.contains { self.matches($0.value, "Copy saved to Files") }
        }
        // Files presents this confirmation in SpringBoard, outside the embedding
        // app's tree. An app-coordinate tap invokes XCTest's default Stop handler.
        if replace != nil {
            let confirmation = XCUIApplication(bundleIdentifier: "com.apple.springboard")
                .alerts.buttons["Replace"]
            XCTAssertTrue(confirmation.waitForExistence(timeout: 5))
            confirmation.tap()
        }
    }

    private func fileDialogRegion() throws -> CGRect {
        let title = try waitForText("Name file")
        // The native host's shared file sheet is compact. Include its title,
        // filename/list and footer, using the visible title as the origin.
        return CGRect(x: title.frame.minX - 24, y: title.frame.minY - 12,
                      width: max(400, title.frame.width + 100), height: 220).intersection(screenFrame)
    }

    private func nativeElement(_ label: String, region: CGRect? = nil, buttonsOnly: Bool = false) throws -> XCUIElement {
        var found: XCUIElement?
        // Labels may separate a document name from its editing badge with two
        // spaces. Match the complete label while allowing that visual spacing.
        let pattern = label.split(whereSeparator: { $0.isWhitespace })
            .map { NSRegularExpression.escapedPattern(for: String($0)) }.joined(separator: "\\s+")
        try waitForState("Native control: \(label)") {
            let query = buttonsOnly ? self.app.buttons : self.app.descendants(matching: .any)
            let candidates = query.matching(NSPredicate(format: "label MATCHES[c] %@", pattern)).allElementsBoundByIndex
            self.nativeDiagnostics = "Requested \(label), region \(String(describing: region))"
            for element in candidates where element.exists {
                let frame = element.frame
                let hittable = element.isHittable
                self.nativeDiagnostics += "\n\(element.label): frame=\(frame), hittable=\(hittable)"
                if hittable && (region?.contains(CGPoint(x: frame.midX, y: frame.midY)) ?? true) {
                    found = element
                    break
                }
            }
            return found != nil
        }
        guard let found else { throw TestFailure.visibleState(label) }
        return found
    }

    private func nativeButton(_ label: String, region: CGRect? = nil) throws -> XCUIElement {
        try nativeElement(label, region: region, buttonsOnly: true)
    }

    private func railSelector() throws -> XCUIElement {
        let tabs = ["Model", "Sketch", "Surface", "Assemble", "Insert", "Inspect", "Manage", "View", "Sheet Metal", "Weldments"]
        var found: XCUIElement?
        try waitForState("The current tool tab is exposed as a native button") {
            found = self.app.buttons.matching(NSPredicate(format: "label IN %@", tabs))
                .allElementsBoundByIndex.first { $0.isHittable && self.ribbon.contains($0.frame) }
            return found != nil
        }
        guard let found else { throw TestFailure.visibleState("Tool tab selector") }
        return found
    }

    private func ensureTools() throws {
        if !app.buttons.matching(NSPredicate(format: "label == %@", "Hide tools")).firstMatch.exists {
            try railSelector().tap()
        }
        _ = try nativeButton("Hide tools")
    }

    private func toolRegion() throws -> CGRect {
        let selector = try railSelector()
        let hide = try nativeButton("Hide tools")
        let bottom = try nativeButton("Browser")
        return CGRect(x: min(selector.frame.minX, hide.frame.minX), y: selector.frame.maxY,
                      width: max(selector.frame.maxX, hide.frame.maxX) - min(selector.frame.minX, hide.frame.minX),
                      height: bottom.frame.minY - selector.frame.maxY - 4)
    }

    private func revealTool(_ label: String) throws -> XCUIElement {
        try ensureTools()
        let region = try toolRegion()
        if let visible = app.buttons.matching(NSPredicate(format: "label ==[c] %@", label))
            .allElementsBoundByIndex.first(where: { $0.isHittable && region.contains($0.frame) }) {
            return visible
        }
        // A previous command may have left this rail scrolled to its last section.
        for _ in 0..<3 {
            coordinate(CGPoint(x: region.midX, y: region.minY + 35)).press(forDuration: 0.1,
                thenDragTo: coordinate(CGPoint(x: region.midX, y: region.maxY - 30)))
        }
        return try revealNativeElement(label, scrolling: region)
    }

    private func tapRibbonTool(_ title: String) throws {
        let labels = ["New Sketch": "Create Sketch", "Rectangle": "2-Point Rectangle", "Dimension": "Sketch Dimension"]
        try revealTool(labels[title] ?? title).tap()
    }

    private func blankSketch() throws {
        try nativeButton("Start page", region: header).tap()
        try tapExactText("New design")
        try tapRibbonTool("New Sketch")
        try showBrowser()
        let origin = try waitForText("Origin", region: browser)
        coordinate(CGPoint(x: 32, y: origin.frame.midY)).tap()
        // OCR can include the plane icon as a prefix (for example "≥ XY").
        // The Browser region has only one XY plane row.
        try tapText("XY", region: browser)
        try assertSketchOpen()
        attachScreenshot("Blank XY sketch opened through the Home page and Browser")
    }

    private func assertSketchOpen() throws {
        try showBrowser()
        _ = try waitForText("Sketch1 (editing)", region: browser)
        _ = try nativeButton("Finish Sketch")
    }

    private func drawRectangle() throws {
        try blankSketch()
        try setInputMode("Finger")
        try assertInputMode("Finger")
        try tapRibbonTool("Rectangle")
        try waitForKeyboard(visible: false)
        let rect = drawingRectangle
        coordinate(rect.origin).press(forDuration: 0.1, thenDragTo: coordinate(CGPoint(x: rect.maxX, y: rect.maxY)))
        XCTAssertFalse(softwareKeyboardVisible(), "Dragging a rectangle must not autofocus temporary dimensions and open the keyboard")
        try waitForRectangle(rect, present: true)
    }

    private func revealExtrusionInBrowser() throws {
        try showBrowser()
        // Creating the sketch expanded Origin. Collapse those reference rows so
        // the new body and feature are visible on both small and large iPads.
        if app.descendants(matching: .any).matching(NSPredicate(format: "label == %@", "XY")).firstMatch.exists {
            let origin = try nativeElement("Origin", region: browser)
            coordinate(CGPoint(x: 32, y: origin.frame.midY)).tap()
        }
        _ = try nativeElement("Body1", region: browser)
        if !app.descendants(matching: .any).matching(NSPredicate(format: "label == %@", "Extrude1")).firstMatch.exists {
            let features = try nativeElement("Features", region: browser)
            coordinate(CGPoint(x: 32, y: features.frame.midY)).tap()
        }
        _ = try nativeElement("Extrude1", region: browser)
    }

    private func confirmExtrusion() throws {
        var confirm: XCUIElement?
        // A compact viewport has an equivalent 48-point OK action even when
        // the side panel's footer needs scrolling. Both commit the same dialog.
        try waitForState("A native extrusion confirmation is reachable") {
            for label in ["Done", "OK"] {
                if let button = self.app.buttons.matching(NSPredicate(format: "label == %@", label))
                    .allElementsBoundByIndex.first(where: { $0.isHittable }) {
                    confirm = button
                    return true
                }
            }
            return false
        }
        guard let confirm else { throw TestFailure.visibleState("Extrusion confirmation") }
        confirm.tap()
    }

    private func extrudeCancelButtonWithoutProfile() throws -> XCUIElement {
        // The docked form exposes its native panel as a single element. Check
        // the rendered Distance row within that panel and use the native corner actions.
        let panel = app.otherElements.matching(NSPredicate(format: "label == %@", "EXTRUDE")).firstMatch
        let screen = screenFrame
        try waitForState("The native Extrude panel is visible") {
            guard panel.exists else { return false }
            let frame = panel.frame
            return !frame.isEmpty && screen.contains(frame)
        }
        _ = try waitForText("Distance", region: panel.frame)

        let headerRegion = header
        let ok = app.buttons.matching(NSPredicate(format: "label == %@", "OK")).firstMatch
        try waitForState("Extrude cannot be confirmed before a profile is selected") {
            ok.exists && !ok.frame.isEmpty && headerRegion.contains(ok.frame) && !ok.isEnabled
        }
        let cancel = try nativeButton("Cancel", region: headerRegion)
        assertTouchTarget(cancel)
        return cancel
    }

    private func openRectangleDimension(systemKeyboard: Bool = true) throws {
        try drawRectangle()
        try tapRibbonTool("Dimension")
        let rect = drawingRectangle
        coordinate(CGPoint(x: rect.midX, y: rect.minY)).tap()
        _ = try nativeElement("Dimension: d1")
        _ = try nativeButton("Clear")
        _ = try nativeButton("Keyboard")
        try waitForKeyboard(visible: false)
        attachScreenshot("A picked rectangle edge opens the touch number pad")
        if systemKeyboard {
            try showSystemKeyboardFromNumberPad()
            attachScreenshot("Real UIKit software keyboard editing a picked rectangle edge")
        }
    }

    private func showSystemKeyboardFromNumberPad() throws {
        let button = try nativeButton("Keyboard")
        XCTAssertGreaterThanOrEqual(button.frame.height, 44)
        XCTAssertTrue(screenFrame.contains(button.frame), "The number pad's Keyboard action stays reachable")
        button.tap()
        try waitForKeyboard(visible: true)
    }

    private func waitForKeyboard(visible: Bool) throws {
        try waitForState(visible ? "UIKit keyboard appears" : "UIKit keyboard is dismissed") {
            self.softwareKeyboardVisible() == visible
        }
    }

    private func softwareKeyboardVisible() -> Bool {
        let keyboard = self.keyboard
        guard keyboard.exists else { return false }
        let frame = keyboard.frame
        // With a connected hardware keyboard, UIKit may retain a zero-height
        // AX keyboard and offscreen keys. That is not a visible software keyboard.
        return frame.height > 0 && frame.intersects(screenFrame)
            && keyboard.keys.allElementsBoundByIndex.contains { key in
                // The mini puts zero-size Padding keys before its real letter keys.
                let keyFrame = key.frame
                return keyFrame.width > 0 && keyFrame.height > 0
                    && keyFrame.intersects(frame) && key.isHittable
            }
    }

    private func tapSoftwareKeys(_ digits: String) throws {
        try waitForKeyboard(visible: true)
        for digit in digits {
            let label = String(digit)
            if !keyboard.keys[label].exists || !keyboard.keys[label].isHittable {
                let numbers = keyboard.descendants(matching: .any).matching(NSPredicate(format: "label MATCHES[c] %@", "(more|numbers|123|more, numbers)")).firstMatch
                XCTAssertTrue(numbers.waitForExistence(timeout: 3), "The UIKit keyboard must expose its number layout")
                XCTAssertTrue(numbers.isHittable, "The UIKit number-layout key must be visible")
                numbers.tap()
            }
            let key = keyboard.keys[label]
            XCTAssertTrue(key.waitForExistence(timeout: 3), "Missing software key \(label)")
            XCTAssertTrue(key.isHittable, "Software key \(label) must be visible")
            key.tap()
        }
    }

    private func tapSoftwareReturn() throws {
        let key = keyboard.descendants(matching: .any).matching(NSPredicate(format: "label MATCHES[c] %@", "(return|done|go)")).firstMatch
        XCTAssertTrue(key.waitForExistence(timeout: 3), "A real UIKit Return key must be visible")
        key.tap()
    }

    private func assertCommittedDimension(_ value: String) throws {
        try waitForKeyboard(visible: false)
        _ = try waitForText("Dimension applied", region: canvas)
        _ = try waitForDimension(value)
        try assertSketchOpen()
    }

    private func waitForDimension(_ value: String) throws -> VisibleText {
        let region = canvas
        // Vision can include a horizontal leader or arrowhead, especially when ending
        // the tool changes the annotation color. Keep the number/unit exact;
        // a leader is separated by whitespace, unlike the renderer's attached
        // minus sign in a negative numeric value.
        let measurement = NSRegularExpression.escapedPattern(for: value) + "(?:[.,]0+)?\\s*mm"
        let pattern = "^(?:[-—–←→•]\\s+)?" + measurement + "(?:\\s+[-—–←→•])?$"
        let matchesMeasurement: (VisibleText) -> Bool = {
            self.normalizedText($0.value).range(of: pattern, options: .regularExpression) != nil
        }
        func recognizedMeasurement(in rows: [VisibleText]) -> VisibleText? {
            if let found = rows.first(where: matchesMeasurement) { return found }
            // Small CAD labels can lose an m or merge a leader with the value.
            // Re-read the complete numeric row at a larger raster size, including
            // ample space on both sides so a real minus sign is never cropped out.
            // Recognition stays independent of the expected value and unit.
            let numericRow = "^[−+—–←→•\\s-]*[0-9]+[.,]?[0-9]*\\s*[a-z]*\\s*[—–←→•-]?$"
            for row in rows where self.normalizedText(row.value).range(of: numericRow, options: .regularExpression) != nil {
                let detail = row.frame.insetBy(dx: -max(24, row.frame.height * 3), dy: -6).intersection(region)
                guard let refined = try? self.recognizeText(in: detail, magnification: 6, languageCorrection: false) else { continue }
                if let found = refined.first(where: matchesMeasurement) { return found }
            }
            return nil
        }
        var found: VisibleText?
        try waitForState("Dimension annotation: \(value) mm") {
            guard let rows = try? self.recognizeText(in: region) else { return false }
            found = recognizedMeasurement(in: rows)
            if found != nil { return true }
            // Vision can omit a small dimension entirely when it downsamples a
            // tall portrait canvas. Read overlapping bands at their native scale;
            // neither the expected number nor the unit is supplied to OCR.
            // Band rows need the same refinement when Vision drops a decimal point.
            for top in stride(from: region.minY, to: region.maxY, by: 160) {
                let band = CGRect(x: region.minX, y: top, width: region.width, height: 200).intersection(region)
                guard let rows = try? self.recognizeText(in: band) else { continue }
                found = recognizedMeasurement(in: rows)
                if found != nil { return true }
            }
            return false
        }
        guard let found else { throw TestFailure.visibleState("Dimension \(value) mm") }
        return found
    }

    private func launch(sample: Bool) throws {
        app.launchArguments = ["--ui-test-run", runID, "-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
        if sample {
            app.launchArguments.append("--sample")
        }
        app.launch()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 20))
        _ = try nativeButton("Start page", region: header)
        if sample {
            _ = try waitForText("Sample Plate", region: header)
        }
    }

    private func recognizeText(in region: CGRect? = nil, magnification: Int = 1, languageCorrection: Bool = true) throws -> [VisibleText] {
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .accurate
        request.recognitionLanguages = ["en-US"]
        request.usesLanguageCorrection = languageCorrection
        request.customWords = ["SolidCraft", "Origin", "Sketch1", "Sketch", "Pencil", "Finger", "Rectangle", "Dimension", "XY", "XZ", "YZ"]
        let screenshot = XCUIScreen.main.screenshot()
        guard let fullImage = uprightImage(screenshot) else { throw TestFailure.visibleState("Screenshot pixels unavailable") }
        let scale = UIScreen.main.scale
        let fullBounds = CGRect(x: 0, y: 0, width: CGFloat(fullImage.width) / scale, height: CGFloat(fullImage.height) / scale)
        let requested = (region ?? fullBounds).intersection(fullBounds)
        guard !requested.isNull && !requested.isEmpty else { throw TestFailure.visibleState("OCR region outside the screen") }
        // Vision downsamples a full iPad screen. Crop before recognition so small
        // footer labels retain their real pixel detail, then restore screen offsets.
        let pixels = CGRect(x: requested.minX * scale, y: requested.minY * scale,
                            width: requested.width * scale, height: requested.height * scale).integral
        guard let image = fullImage.cropping(to: pixels) else { throw TestFailure.visibleState("OCR crop unavailable") }
        let recognitionImage: CGImage
        if magnification > 1 {
            guard let context = CGContext(data: nil, width: image.width * magnification, height: image.height * magnification,
                                          bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                                          bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else {
                throw TestFailure.visibleState("OCR magnification unavailable")
            }
            context.interpolationQuality = .high
            context.draw(image, in: CGRect(x: 0, y: 0, width: context.width, height: context.height))
            guard let enlarged = context.makeImage() else { throw TestFailure.visibleState("OCR magnified pixels unavailable") }
            recognitionImage = enlarged
        } else {
            recognitionImage = image
        }
        try VNImageRequestHandler(cgImage: recognitionImage, options: [:]).perform([request])
        let bounds = CGRect(x: pixels.minX / scale, y: pixels.minY / scale, width: CGFloat(image.width) / scale, height: CGFloat(image.height) / scale)
        let rows = (request.results ?? []).compactMap { observation -> VisibleText? in
            guard let candidate = observation.topCandidates(1).first else { return nil }
            let rect = observation.boundingBox
            return VisibleText(value: candidate.string, frame: CGRect(
                x: bounds.minX + rect.minX * bounds.width,
                y: bounds.minY + (1 - rect.maxY) * bounds.height,
                width: rect.width * bounds.width,
                height: rect.height * bounds.height
            ))
        }
        lastText = rows.map { "\($0.value) @ \($0.frame)" }.joined(separator: "\n")
        // Ribbon labels wrap. Merge only adjacent, horizontally aligned lines;
        // never join unrelated text just to satisfy an assertion.
        var merged = rows
        for top in rows {
            for bottom in rows where bottom.frame.minY >= top.frame.maxY - 2
                && bottom.frame.minY - top.frame.maxY < 10
                && abs(top.frame.midX - bottom.frame.midX) < 12 {
                merged.append(VisibleText(value: top.value + " " + bottom.value, frame: top.frame.union(bottom.frame)))
            }
        }
        return merged
    }

    private func normalizedText(_ text: String) -> String {
        text.folding(options: [.caseInsensitive, .diacriticInsensitive], locale: .init(identifier: "en_US"))
            // Vision can transcribe a small Latin i as the visually similar dotless i.
            .replacingOccurrences(of: "ı", with: "i")
    }

    private func matches(_ text: String, _ wanted: String) -> Bool {
        normalizedText(text)
            .replacingOccurrences(of: " ", with: "")
            .contains(normalizedText(wanted).replacingOccurrences(of: " ", with: ""))
    }

    @discardableResult
    private func waitForText(_ text: String, region: CGRect? = nil, timeout: TimeInterval = 12) throws -> VisibleText {
        var found: VisibleText?
        try waitForState("Visible text: \(text)", timeout: timeout) {
            guard let rows = try? self.recognizeText(in: region) else { return false }
            found = rows.first {
                self.matches($0.value, text) && (region?.contains(CGPoint(x: $0.frame.midX, y: $0.frame.midY)) ?? true)
            }
            return found != nil
        }
        guard let found else { throw TestFailure.visibleState(text) }
        return found
    }

    private func waitForState(_ description: String, timeout: TimeInterval = 12, condition: @escaping () -> Bool) throws {
        let predicate = NSPredicate { _, _ in condition() }
        let expectation = XCTNSPredicateExpectation(predicate: predicate, object: nil)
        guard XCTWaiter.wait(for: [expectation], timeout: timeout) == .completed else {
            XCTFail("Timed out waiting for \(description). Screenshot OCR:\n\(lastText)")
            throw TestFailure.visibleState(description)
        }
    }

    private func coordinate(_ point: CGPoint) -> XCUICoordinate {
        app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: point.x, dy: point.y))
    }

    private func tapText(_ text: String, region: CGRect? = nil) throws {
        let row = try waitForText(text, region: region)
        coordinate(CGPoint(x: row.frame.midX, y: row.frame.midY)).tap()
    }

    private func waitForExactText(_ text: String, region: CGRect? = nil, allowIconPrefix: Bool = false) throws -> VisibleText {
        var found: VisibleText?
        let wanted = normalizedText(text)
        let pattern = "^[^\\p{L}\\p{N}]*" + NSRegularExpression.escapedPattern(for: wanted) + "$"
        try waitForState("Exact visible text: \(text)") {
            found = (try? self.recognizeText(in: region))?.first {
                let normalized = self.normalizedText($0.value)
                let equal = allowIconPrefix ? normalized.range(of: pattern, options: .regularExpression) != nil : normalized == wanted
                return equal
                    && (region?.contains(CGPoint(x: $0.frame.midX, y: $0.frame.midY)) ?? true)
            }
            return found != nil
        }
        guard let found else { throw TestFailure.visibleState(text) }
        return found
    }

    private func tapExactText(_ text: String, region: CGRect? = nil, allowIconPrefix: Bool = false) throws {
        let found = try waitForExactText(text, region: region, allowIconPrefix: allowIconPrefix)
        coordinate(CGPoint(x: found.frame.midX, y: found.frame.midY)).tap()
    }

    private func waitForTextToDisappear(_ text: String, region: CGRect? = nil) throws {
        try waitForState("Text disappears: \(text)") {
            guard let rows = try? self.recognizeText(in: region) else { return false }
            return !rows.contains {
                self.matches($0.value, text) && (region?.contains(CGPoint(x: $0.frame.midX, y: $0.frame.midY)) ?? true)
            }
        }
    }

    private func waitForRectangle(_ rect: CGRect, present: Bool) throws {
        try waitForState(present ? "Four drawn rectangle edges" : "Undo removes the drawn rectangle") {
            guard let coverage = try? self.rectangleEdgeCoverage(rect) else { return false }
            return present ? coverage.allSatisfy { $0 > 0.7 } : coverage.allSatisfy { $0 < 0.25 }
        }
    }

    private func rectangleEdgeCoverage(_ rect: CGRect, selectedOnly: Bool = false) throws -> [Double] {
        guard let image = uprightImage(XCUIScreen.main.screenshot()) else {
            throw TestFailure.visibleState("Screenshot pixels unavailable")
        }
        let width = image.width
        let height = image.height
        var pixels = [UInt8](repeating: 0, count: width * height * 4)
        guard let context = CGContext(data: &pixels, width: width, height: height, bitsPerComponent: 8,
                                      bytesPerRow: width * 4, space: CGColorSpaceCreateDeviceRGB(),
                                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue | CGBitmapInfo.byteOrder32Big.rawValue) else {
            throw TestFailure.visibleState("Screenshot pixel context unavailable")
        }
        context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        let scaleX = UIScreen.main.scale
        let scaleY = scaleX
        func blueNear(_ point: CGPoint) -> Bool {
            let px = Int(point.x * scaleX)
            let py = Int(point.y * scaleY)
            let radius = Int(7 * max(scaleX, scaleY))
            for y in max(0, py - radius)...min(height - 1, py + radius) {
                for x in max(0, px - radius)...min(width - 1, px + radius) {
                    let at = (y * width + x) * 4
                    let red = Int(pixels[at])
                    let green = Int(pixels[at + 1])
                    let blue = Int(pixels[at + 2])
                    // The shared default palette uses (0, 127, 255) for the
                    // selected edge core, distinct from sketch blue (30, 90, 200).
                    if selectedOnly {
                        if red < 20 && green > 105 && green < 155 && blue > 225 { return true }
                        continue
                    }
                    if blue > red + 35 && blue > green + 25 && blue > 110 { return true }
                }
            }
            return false
        }
        let edges = [
            (CGPoint(x: rect.minX, y: rect.minY), CGPoint(x: rect.maxX, y: rect.minY)),
            (CGPoint(x: rect.maxX, y: rect.minY), CGPoint(x: rect.maxX, y: rect.maxY)),
            (CGPoint(x: rect.maxX, y: rect.maxY), CGPoint(x: rect.minX, y: rect.maxY)),
            (CGPoint(x: rect.minX, y: rect.maxY), CGPoint(x: rect.minX, y: rect.minY)),
        ]
        return edges.map { start, end in
            let hits = (1...40).filter { index in
                let t = CGFloat(index) / 41
                return blueNear(CGPoint(x: start.x + (end.x - start.x) * t, y: start.y + (end.y - start.y) * t))
            }.count
            return Double(hits) / 40
        }
    }

    private func attachScreenshot(_ name: String) {
        let attachment = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }
}
