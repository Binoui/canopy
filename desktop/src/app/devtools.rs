#[derive(Clone, Copy, PartialEq)]
pub enum InspectAt {
    Page,
    Element { x: i32, y: i32 },
}

pub struct Inspection {
    pub request: u32,
    pub target: u32,
    frontend: Option<u32>,
    size: Option<(u32, u32)>,
}

#[derive(Debug, PartialEq)]
pub enum Reply {
    Opened,
    Closed,
    Ignore,
}

impl Inspection {
    pub fn new(request: u32, target: u32) -> Self {
        Self {
            request,
            target,
            frontend: None,
            size: None,
        }
    }

    pub fn open(&self, at: InspectAt) -> String {
        let open = format!("devtools {} {} open", self.request, self.target);
        match at {
            InspectAt::Page => open,
            InspectAt::Element { x, y } => format!("{open} {x} {y}"),
        }
    }

    pub fn receive(&mut self, request: u32, target: u32, frontend: u32) -> Reply {
        if self.request != request || self.target != target {
            return Reply::Ignore;
        }
        if frontend == 0 {
            self.frontend = None;
            self.size = None;
            return Reply::Closed;
        }
        if frontend <= target || self.frontend.is_some() {
            return Reply::Ignore;
        }
        self.frontend = Some(frontend);
        Reply::Opened
    }

    pub fn set_screencast_viewport(&mut self, size: (u32, u32)) -> Option<String> {
        let id = self.frontend?;
        if self.size == Some(size) {
            return None;
        }
        self.size = Some(size);
        Some(format!("viewport {id} {} {} 60 1", size.0, size.1))
    }

    pub fn accepts(&self, frontend: u32, size: (u32, u32)) -> bool {
        self.frontend == Some(frontend) && self.size == Some(size)
    }

    pub fn input(&self, focused: Option<u32>, painted: Option<u32>) -> Option<u32> {
        self.frontend
            .filter(|_| focused == Some(self.target) && painted == self.frontend)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_pointer_request_supplies_inspect_coordinates() {
        let tools = Inspection::new(1, 7);
        assert_eq!(tools.open(InspectAt::Page), "devtools 1 7 open");
        assert_eq!(
            tools.open(InspectAt::Element { x: 15, y: 170 }),
            "devtools 1 7 open 15 170"
        );
    }

    #[test]
    fn only_the_requested_live_document_can_receive_inspector_input() {
        let mut tools = Inspection::new(1, 7);
        assert_eq!(tools.input(Some(7), Some(9)), None);
        assert_eq!(tools.receive(1, 8, 9), Reply::Ignore);
        assert_eq!(tools.receive(1, 7, 7), Reply::Ignore);
        assert_eq!(tools.receive(1, 7, 6), Reply::Ignore);
        assert_eq!(tools.input(Some(7), Some(9)), None);
        assert_eq!(tools.receive(1, 7, 9), Reply::Opened);
        assert_eq!(tools.input(Some(7), None), None);
        assert_eq!(tools.input(Some(7), Some(9)), Some(9));
        assert_eq!(tools.input(Some(8), Some(9)), None);
        assert_eq!(tools.input(None, Some(9)), None);
    }

    #[test]
    fn only_the_current_viewport_can_paint() {
        let mut tools = Inspection::new(1, 7);
        let size = (1280, 556);
        assert_eq!(tools.set_screencast_viewport(size), None);
        assert_eq!(tools.receive(1, 7, 10), Reply::Opened);
        assert!(!tools.accepts(10, size));
        assert_eq!(
            tools.set_screencast_viewport(size).as_deref(),
            Some("viewport 10 1280 556 60 1")
        );
        assert!(!tools.accepts(9, size));
        assert!(!tools.accepts(10, (556, 556)));
        assert!(tools.accepts(10, size));
        assert_eq!(tools.set_screencast_viewport(size), None);
        assert!(tools.set_screencast_viewport((1150, 511)).is_some());
        assert!(!tools.accepts(10, size));
        assert!(tools.accepts(10, (1150, 511)));
    }

    #[test]
    fn delayed_open_and_close_cannot_replace_a_reopened_inspector() {
        let mut tools = Inspection::new(2, 7);
        assert_eq!(tools.receive(1, 7, 9), Reply::Ignore);
        assert_eq!(tools.receive(2, 7, 10), Reply::Opened);
        assert_eq!(tools.receive(2, 7, 11), Reply::Ignore);
        assert_eq!(tools.receive(1, 7, 0), Reply::Ignore);
        assert_eq!(tools.input(Some(7), Some(9)), None);
        assert_eq!(tools.input(Some(7), Some(10)), Some(10));
        assert_eq!(tools.receive(2, 7, 0), Reply::Closed);
        assert_eq!(tools.input(Some(7), Some(10)), None);
    }
}
