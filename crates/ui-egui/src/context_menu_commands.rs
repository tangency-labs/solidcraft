//! Context operations implemented by the desktop host. The keys describe the
//! captured object (alternatives depend on the target). No client supplies
//! these parameters at activation. Promote a row by registering its command
//! and removing its entry here once the engine owns its implementation.
use crate::ui_intent::{ActionRef, UiAction};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    Browser,
    History,
    Selection,
    View,
    Local,
}

pub(super) fn host_operation(id: &str) -> Option<(Route, &'static str)> {
    use Route::*;
    Some(match id {
        "ui.activate" => (Browser, "component"),
        "ui.addNoteHere" => (Selection, "anchor"),
        "ui.animateJoint" => (Browser, "joint"),
        "ui.annotateOnPlane" => (Selection, "plane"),
        "ui.appBarEdit" => (Local, "item,action"),
        "ui.appearance" => (Browser, "component|bodies|faces"),
        "ui.bodiesFolderVisible" => (View, "component,scope"),
        "ui.calibrateCanvas" => (Browser, "canvas"),
        "ui.cancelSketch" => (Selection, ""),
        "ui.canvasLocked" => (Browser, "canvases,locked"),
        "ui.canvasVisible" => (Browser, "canvases,visible"),
        "ui.changeConfiguration" => (Browser, "component,occurrence"),
        "ui.clear" => (Selection, ""),
        "ui.closeGroup" => (Browser, "group"),
        "ui.copy" => (Browser, ""),
        "ui.copyDesign" => (Browser, ""),
        "ui.copyMessage" => (History, "feature"),
        "ui.customOpacity" => (View, "paths|bodies"),
        "ui.cut" => (Browser, ""),
        "ui.delete" => (Browser, "selection or explicit targets"),
        "ui.deleteAfterMarker" => (History, "features"),
        "ui.deleteAnnotation" => (Selection, "annotation"),
        "ui.deleteAnnotationPlane" => (Selection, "plane"),
        "ui.deleteFeatures" => (History, "features"),
        "ui.deleteNote" => (Selection, "note"),
        "ui.deletePlaneDimension" => (Selection, "dimension,plane"),
        "ui.deleteSavedSection" => (View, "section"),
        "ui.designProperties" => (Browser, ""),
        "ui.drawingEdit" => (Selection, "object"),
        "ui.drawingHideBody" => (Selection, "body,path,view"),
        "ui.drawingRenameView" => (Selection, "object"),
        super::TITLE_LOGO | super::TITLE_LOGO_REMOVE => (Selection, "sheet,cell"),
        "ui.driveJoint" => (Browser, "joint"),
        "ui.editAnnotation" => (Selection, "annotation"),
        "ui.editCanvas" => (Browser, "canvas"),
        "ui.editContents" => (Browser, "group,sketch"),
        "ui.editDimensions" => (Browser, "sketch"),
        "ui.editEquationCurve" => (Selection, "curve"),
        "ui.editFeature" => (Browser, "feature"),
        "ui.editInPlace" => (Browser, "component,path"),
        "ui.editJoint" => (Browser, "joint"),
        "ui.editJointLimits" => (Browser, "joint"),
        "ui.editLink" => (Browser, "link"),
        "ui.editNote" => (Selection, "note"),
        "ui.editOffsetCurve" => (Selection, "link"),
        "ui.editPointCloud" => (Browser, "cloud"),
        "ui.editSavedSection" => (View, "section"),
        "ui.editSection" => (View, "plane"),
        "ui.editSectionView" => (View, "plane"),
        "ui.editSketch" => (Browser, "sketch"),
        "ui.editSketchPattern" => (Selection, "pattern"),
        "ui.enterBrush3d" => (Browser, "sketch"),
        "ui.export" => (Browser, "component,bodies"),
        "ui.exportDxf" => (Browser, "sketch"),
        "ui.exportFaceDxf" => (Browser, "body,point"),
        "ui.exportSvg" => (Browser, "sketch"),
        "ui.extractComponent" => (Browser, "component"),
        "ui.extrudeSketch" => (Browser, "sketch"),
        "ui.findBrowser" => (View, "body|component|construction|feature|features"),
        "ui.findJoint" => (View, "joint"),
        "ui.findTimeline" => (View, "body|feature|features|transfer"),
        "ui.finishSketch" => (Selection, ""),
        "ui.fit" => (View, ""),
        "ui.fix" => (Selection, "entities"),
        "ui.groupContentsVisible" => (View, "group,scope"),
        "ui.groupFeatures" => (Browser, "features,parent"),
        "ui.groupProperties" => (Browser, "group,sketch"),
        "ui.groupSelected" => (Browser, "component,folder,path,group,items"),
        "ui.hide" => (View, "bodies"),
        "ui.hideNote" => (Selection, "note"),
        "ui.hideSketch" => (View, "sketch"),
        "ui.historyClear" => (History, ""),
        "ui.historyTransport" => (History, "control"),
        "ui.home" => (View, ""),
        "ui.horizontalConstraint" => (Selection, ""),
        "ui.insertBrowse" => (Local, ""),
        "ui.insertOpenDesign" => (Local, "name,path,unsaved"),
        "ui.isolate" => (View, "bodies"),
        "ui.isolateOccurrence" => (View, "path,paths"),
        "ui.lock" => (Browser, "bodies"),
        "ui.loftAddConnector" => (Selection, ""),
        "ui.lookAt" => (View, "plane,sketch"),
        "ui.material" => (Browser, "bodies"),
        "ui.moveBodies" => (Browser, "bodies"),
        "ui.moveOccurrence" => (Browser, "occurrence,path,component"),
        "ui.nameDimension" => (View, "constraint"),
        "ui.newGroup" => (Browser, "component,folder,path,group"),
        "ui.newView" => (View, ""),
        "ui.openLinkedDesign" => (Browser, "component"),
        "ui.originAll" => (View, ""),
        "ui.originPart" => (View, "keys,show"),
        "ui.paste" => (Browser, "component,folder,group,path"),
        "ui.pasteInPlace" => (Selection, ""),
        "ui.pasteNew" => (Browser, "component,folder,group,path"),
        "ui.properties" => (Browser, "component,occurrence,bodies"),
        "ui.quickAccessAdd" => (Local, "command"),
        "ui.quickAccessRemove" => (Local, "command"),
        "ui.redefineSketch" => (Browser, "sketch"),
        "ui.relinkPlacement" => (Browser, "component,occurrence"),
        "ui.relinkSource" => (Browser, "component,occurrence"),
        "ui.relinkSourceNames" => (Browser, "component"),
        "ui.removeSectionPlane" => (View, "plane"),
        "ui.removeTubes" => (Selection, ""),
        "ui.rename" => (Browser, "bodies,body,canvas,component,dialog,feature,group,joint,section,selection,view"),
        "ui.repairLink" => (Browser, "link"),
        "ui.repeat" => (Local, ""),
        "ui.replaceSketchFromFile" => (Browser, "sketch"),
        "ui.restoreView" => (View, "saved,view"),
        "ui.revolveSketch" => (Browser, "sketch"),
        "ui.saveMesh" => (Browser, "bodies"),
        "ui.savePartFile" => (Browser, "component"),
        "ui.saveSection" => (View, "plane"),
        "ui.sectionView" => (View, "face,plane"),
        "ui.sectionViewOff" => (View, "plane"),
        "ui.selectGroup" => (Browser, "group"),
        "ui.selectOther" => (Selection, ""),
        "ui.sendToSlicer" => (Browser, "bodies"),
        "ui.setHome" => (View, ""),
        "ui.shortcutKey" => (Local, "command"),
        "ui.shortcutPin" => (Local, "command"),
        "ui.show" => (View, "bodies"),
        "ui.showAll" => (View, ""),
        "ui.showAllBodies" => (View, ""),
        "ui.showSketch" => (View, "sketch"),
        "ui.sketchesFolderVisible" => (View, "component,scope"),
        "ui.splitPartFiles" => (Browser, ""),
        "ui.straightenCanvas" => (Browser, "canvas"),
        "ui.tangentChain" => (Selection, ""),
        "ui.toolbarCustomize" => (Local, ""),
        "ui.toolbarPin" => (Local, "command"),
        "ui.toolbarRemove" => (Local, "command"),
        "ui.toolbarReset" => (Local, "tab"),
        "ui.toolbarSize" => (Local, "command,small"),
        "ui.toolbarTab" => (Local, "tab,shown"),
        "ui.traceCanvasRegion" => (Browser, "canvas"),
        "ui.ungroup" => (Browser, "group"),
        "ui.unisolate" => (View, ""),
        "ui.unsection" => (View, ""),
        "ui.updateView" => (View, "view"),
        "ui.verticalConstraint" => (Selection, ""),
        "ui.workspaceLayoutPreferences" => (Local, ""),
        "ui.workspaceSaveLayout" => (Local, ""),
        "ui.zoomTo" => (View, "items"),
        _ => return None,
    })
}

pub(super) fn ui_action(id: &str) -> Option<UiAction> {
    Some(match id {
        "ui.analysisVisible"
        | "ui.folderVisible"
        | "ui.historyPlayButton"
        | "ui.historyShowHidden"
        | "ui.origin"
        | "ui.savedSectionVisible"
        | "ui.sectionVisible"
        | "ui.sketchDims"
        | "ui.sketchProfile"
        | "ui.timeline2dActivation"
        | "ui.timeline2dCellDots"
        | "ui.togglePlacementDiameter" => UiAction::Toggle,
        "ui.librarySort"
        | "ui.nav"
        | "ui.navPreset"
        | "ui.navigatorStyle"
        | "ui.timeline2dUnsuppress"
        | "ui.workspace.design"
        | "ui.workspace.drawing"
        | "ui.workspace.render" => UiAction::ApplyPreset,
        id if id.starts_with("ui.workspace.plugin:") => UiAction::ApplyPreset,
        _ => return None,
    })
}

pub(super) fn action(id: &str, params: &mut Option<Value>) -> ActionRef {
    if let Some(action) = ui_action(id) {
        return ActionRef::Ui(action);
    }
    #[cfg(test)]
    assert!(host_operation(id).is_some() || solidcraft_engine::find_command(id).is_some(), "unrouted menu command {id}");
    ActionRef::Command { id: id.to_owned(), params: params.take() }
}
